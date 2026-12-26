//! Faro's settings window. Every control writes its key to `faro.toml` as soon
//! as it changes; the daemon watches the file and reloads.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

mod model;

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use cosmic::ApplicationExt as _;
use cosmic::{
    Element,
    app::{Core, Settings, Task},
    iced::{Alignment, Length, Size, widget::operation::AbsoluteOffset},
    widget::{
        self, ContextDrawer,
        about::About,
        settings,
        toaster::{Toast, Toasts},
    },
};
use faro::{config_worker, icon_helper::IconHelper, launch, setup};
use model::{AppChoice, NumField, PinOp, Store, WidthUnit};

const NAME: &str = "Faro";
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const ICON_SIZE: u16 = 28;
/// How often the file is checked for edits made elsewhere.
const FILE_POLL: Duration = Duration::from_secs(1);
/// How long a toast offers Undo.
const UNDO_TIME: Duration = Duration::from_secs(15);
/// The settings page's scroll area, so its position survives a visit to "Add app".
static SETTINGS_SCROLL: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("settings-scroll"));
/// The "Add app" search field.
static SEARCH_FIELD: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("app-search"));

fn main() -> cosmic::iced::Result {
    let settings = Settings::default()
        .size(Size::new(640.0, 760.0))
        .size_limits(cosmic::iced::Limits::NONE.min_width(420.0).min_height(360.0));
    cosmic::app::run_single_instance::<App>(settings, Flags)
}

/// Launch arguments: none. A second `faro settings` hands them to the running
/// window, which comes to the front.
#[derive(Clone)]
struct Flags;

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;
}

#[derive(Debug, Clone)]
enum Message {
    Layout(usize),
    Blur(bool),
    Number(NumField, i32),
    WidthUnit(usize),
    Backend(usize),
    Pin(PinOp),
    /// App icons found in the background, by app id.
    IconsResolved(Vec<(String, Option<PathBuf>)>),
    OpenPicker,
    ClosePicker,
    PickerQuery(String),
    PickApp(String),
    AltTab(bool),
    Reset,
    UndoReset,
    /// The toast's close button.
    CloseToast,
    /// Puts the last removed pinned app back.
    UndoRemove,
    /// The time to undo what the toast with this number says is up.
    ToastExpired(u32),
    /// How far down the settings page is.
    Scrolled(f32),
    ShowSwitcher,
    /// `faro show` finished; the text is why it failed.
    ShowSwitcherDone(Option<String>),
    ToggleAbout,
    OpenUrl(String),
    /// Time to look for edits made to the file elsewhere.
    CheckFile,
}

/// A pinned app as listed: its display name and icon, looked up when the
/// list changes rather than on every redraw.
struct PinRow {
    app_id: String,
    name: String,
    icon: Option<PathBuf>,
}

struct App {
    core: Core,
    store: Store,
    /// Installed apps the "Add app" page offers.
    apps: Vec<AppChoice>,
    pinned_rows: Vec<PinRow>,
    /// The "Add app" search text while the picker is open.
    picker: Option<String>,
    bound: bool,
    /// Under the Alt+Tab toggle: why turning it on did not take effect.
    alt_tab_note: Option<String>,
    about: About,
    /// Holds the one toast there is: "Settings reset" or a removed app.
    toasts: Toasts<Message>,
    /// Which toast is up, so an older one's timer is ignored.
    toast_number: u32,
    /// Removed pinned apps the toast can put back, the latest last: id, name and place.
    removed: Vec<(String, String, usize)>,
    scrolled: f32,
}

fn about() -> About {
    About::default()
        .name(NAME)
        .icon(widget::icon::from_name(launch::SETTINGS_APP_ID))
        .version(env!("CARGO_PKG_VERSION"))
        .author("Preston Brown")
        .comments("Alt+Tab window switcher for COSMIC with live window previews")
        .license("LGPL-3.0-only")
        .license_url("https://spdx.org/licenses/LGPL-3.0-only")
        .links([
            ("Source code", REPOSITORY.to_owned()),
            ("Support", format!("{REPOSITORY}/issues")),
        ])
}

impl App {
    fn rebuild_pinned_rows(&mut self) {
        self.pinned_rows = self
            .store
            .config()
            .pinned
            .iter()
            .map(|app_id| PinRow {
                app_id: app_id.clone(),
                name: IconHelper::app_name(app_id),
                icon: IconHelper::icon_path_for_app_id(app_id),
            })
            .collect();
    }

    /// Runs an edit, then refreshes what is derived from the pinned list.
    fn edit(&mut self, change: impl FnOnce(&mut Store)) {
        let before = self.store.config().pinned.clone();
        change(&mut self.store);
        if self.store.config().pinned != before {
            self.rebuild_pinned_rows();
        }
    }

    /// Shows a toast with Undo in place of the one that is up.
    fn offer_undo(&mut self, said: String, undo: Message) -> Task<Message> {
        self.drop_toast();
        let number = self.toast_number;
        // The toast's own timer is not used: it names a toast this window cannot
        // tell from a later one.
        drop(
            self.toasts
                .push(Toast::new(said).action("Undo".to_owned(), move |_| undo.clone())),
        );
        cosmic::task::future(async move {
            tokio::time::sleep(UNDO_TIME).await;
            Message::ToastExpired(number)
        })
    }

    /// The old settings of a reset are kept until its toast goes.
    fn offer_undo_reset(&mut self) -> Task<Message> {
        self.removed.clear();
        self.offer_undo("Settings reset".to_owned(), Message::UndoReset)
    }

    fn offer_undo_remove(&mut self) -> Task<Message> {
        let Some((_, name, _)) = self.removed.last() else {
            self.drop_toast();
            return Task::none();
        };
        let said = format!("{name} removed");
        self.offer_undo(said, Message::UndoRemove)
    }

    fn remove_pin(&mut self, app_id: String) -> Task<Message> {
        let Some(at) = self.pinned_rows.iter().position(|row| row.app_id == app_id) else {
            return Task::none();
        };
        let name = self.pinned_rows[at].name.clone();
        self.edit(|store| store.pins(PinOp::Remove(app_id.clone())));
        if self.pinned_rows.iter().any(|row| row.app_id == app_id) {
            return Task::none();
        }
        // Undoing an earlier reset would also undo this removal, so its offer ends here.
        self.store.forget_reset();
        self.removed.push((app_id, name, at));
        self.offer_undo_remove()
    }

    /// The toast is closed or its time is up: what it offered stays done.
    fn dismiss_toast(&mut self) {
        self.drop_toast();
        self.removed.clear();
        self.store.forget_reset();
    }

    fn drop_toast(&mut self) {
        self.toasts = Toasts::new(|_| Message::CloseToast);
        self.toast_number += 1;
    }

    fn close_picker(&mut self) -> Task<Message> {
        if self.picker.take().is_none() {
            return Task::none();
        }
        cosmic::iced::widget::operation::scroll_to(
            SETTINGS_SCROLL.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(self.scrolled),
            },
        )
    }

    fn set_alt_tab(&mut self, on: bool) {
        self.alt_tab_note = None;
        let result = if on {
            launch::find_installed("faro")
                .and_then(|exe| setup::install_with(&exe))
                .map(|report| {
                    if report.alt_tab_taken_by_other {
                        self.alt_tab_note = Some("Alt+Tab is bound to another program. Faro left it alone.".into());
                    }
                })
        } else {
            setup::uninstall()
        };
        self.store.report(result.err().map(|err| format!("{err:#}")));
        self.bound = setup::is_bound_for_user();
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = launch::SETTINGS_APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _flags: Flags) -> (Self, Task<Message>) {
        core.set_header_title("Faro Settings".into());
        let mut app = App {
            core,
            store: Store::open(config_worker::config_file_path()),
            apps: IconHelper::installed_entries()
                .iter()
                .filter(|entry| entry.is_listed())
                .map(|entry| AppChoice {
                    app_id: entry.app_id().to_owned(),
                    name: entry.name_or(entry.app_id()).to_owned(),
                    icon: None,
                })
                .collect(),
            pinned_rows: Vec::new(),
            picker: None,
            bound: setup::is_bound_for_user(),
            alt_tab_note: None,
            about: about(),
            toasts: Toasts::new(|_| Message::CloseToast),
            toast_number: 0,
            removed: Vec::new(),
            scrolled: 0.0,
        };
        app.rebuild_pinned_rows();
        // A reset the last window closed on can still be taken back.
        let undo = if app.store.reset_pending() {
            app.offer_undo_reset()
        } else {
            Task::none()
        };
        let title = app.set_window_title("Faro Settings".into(), app.core.main_window_id().unwrap());
        let app_ids: Vec<String> = app.apps.iter().map(|app| app.app_id.clone()).collect();
        let icons = cosmic::task::future(async move {
            let found = tokio::task::spawn_blocking(move || {
                app_ids
                    .into_iter()
                    .map(|app_id| {
                        let icon = IconHelper::icon_path_for_app_id(&app_id);
                        (app_id, icon)
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();
            Message::IconsResolved(found)
        });
        (app, Task::batch([title, icons, undo]))
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        vec![
            widget::button::standard("Show switcher")
                .on_press(Message::ShowSwitcher)
                .into(),
        ]
    }

    /// A second `faro settings` lands here. The activation token it carried
    /// has already been used to raise the window; without one the best the
    /// window can do is ask for focus.
    fn dbus_activation(&mut self, _message: cosmic::dbus_activation::Message) -> Task<Message> {
        match self.core.main_window_id() {
            Some(id) => cosmic::iced::window::gain_focus(id),
            None => Task::none(),
        }
    }

    /// Asked for only while the drawer is on screen.
    fn context_drawer(&self) -> ContextDrawer<'_, Message> {
        widget::context_drawer(
            widget::about(&self.about, |url| Message::OpenUrl(url.to_owned())),
            Message::ToggleAbout,
        )
    }

    /// Closes the top thing: the About drawer, else the "Add app" page.
    fn on_escape(&mut self) -> Task<Message> {
        if self.core.show_context() {
            self.core.set_show_context(false);
            return Task::none();
        }
        self.close_picker()
    }

    fn subscription(&self) -> cosmic::iced::Subscription<Message> {
        cosmic::iced::time::every(FILE_POLL).map(|_| Message::CheckFile)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Layout(index) => {
                if let Some(style) = model::layout_at(index) {
                    self.edit(|store| store.set_style(style));
                }
            }
            Message::Blur(on) => self.edit(|store| store.set_blur(on)),
            Message::Number(field, value) => self.edit(|store| store.set_number(field, value)),
            Message::WidthUnit(index) => {
                if let Some(unit) = WidthUnit::at(index) {
                    self.edit(|store| store.set_width_unit(unit));
                }
            }
            Message::Backend(index) => {
                if let Some(backend) = model::graphics_at(index) {
                    self.edit(|store| store.set_backend(backend));
                }
            }
            Message::Pin(PinOp::Remove(app_id)) => return self.remove_pin(app_id),
            Message::Pin(op) => self.edit(|store| store.pins(op)),
            Message::UndoRemove => {
                if let Some((app_id, _, at)) = self.removed.pop() {
                    self.edit(|store| store.pins(PinOp::Insert(app_id, at)));
                    return self.offer_undo_remove();
                }
            }
            Message::IconsResolved(icons) => model::fill_icons(&mut self.apps, icons),
            Message::OpenPicker => {
                self.picker = Some(String::new());
                return cosmic::widget::text_input::focus(SEARCH_FIELD.clone());
            }
            Message::ClosePicker => return self.close_picker(),
            Message::Scrolled(y) => self.scrolled = y,
            Message::PickerQuery(query) => self.picker = Some(query),
            Message::PickApp(app_id) => {
                self.edit(|store| store.pins(PinOp::Add(app_id)));
                return self.close_picker();
            }
            Message::AltTab(on) => self.set_alt_tab(on),
            Message::Reset => {
                let mut undoable = false;
                self.edit(|store| undoable = store.reset());
                if undoable {
                    return self.offer_undo_reset();
                }
            }
            Message::UndoReset => {
                self.drop_toast();
                self.edit(Store::undo_reset);
            }
            Message::CloseToast => self.dismiss_toast(),
            Message::ToastExpired(number) => {
                if number == self.toast_number {
                    self.dismiss_toast();
                }
            }
            Message::ShowSwitcher => {
                return cosmic::task::future(async {
                    let result =
                        tokio::task::spawn_blocking(|| launch::run_program("faro", &["show", "--stay-open"])).await;
                    Message::ShowSwitcherDone(match result {
                        Ok(Ok(())) => None,
                        Ok(Err(err)) => Some(format!("{err:#}")),
                        Err(err) => Some(err.to_string()),
                    })
                });
            }
            Message::ShowSwitcherDone(error) => self.store.report(error),
            Message::ToggleAbout => {
                let show = !self.core.show_context();
                self.core.set_show_context(show);
            }
            Message::OpenUrl(url) => {
                let opened = launch::spawn_detached(std::process::Command::new("xdg-open").arg(&url));
                self.store
                    .report(opened.err().map(|err| format!("Could not open {url}: {err}")));
            }
            Message::CheckFile => {
                let before = self.store.config().pinned.clone();
                if self.store.refresh_if_changed() && self.store.config().pinned != before {
                    self.rebuild_pinned_rows();
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let page = match &self.picker {
            Some(query) => self.picker_view(query),
            None => widget::scrollable(centered(self.settings_view()))
                .id(SETTINGS_SCROLL.clone())
                .on_scroll(|view| Message::Scrolled(view.absolute_offset().y))
                .into(),
        };
        widget::toaster(&self.toasts, page)
    }
}

/// A page's content in a column at most 720 wide, in the middle of the window.
fn centered<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    let column = widget::column::with_children(vec![content])
        .max_width(720)
        .padding([0, 16, 16, 16]);
    widget::container(column).center_x(Length::Fill).into()
}

impl App {
    fn settings_view(&self) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let mut page = vec![];
        if let Some(error) = self.store.banner() {
            page.push(
                widget::container(widget::text::body(error.to_owned()))
                    .class(cosmic::theme::Container::custom(widget::warning::warning_container))
                    .padding(space.space_xs)
                    .width(Length::Fill)
                    .into(),
            );
        }
        page.push(self.alt_tab_section());
        page.push(self.switcher_section());
        page.push(self.pinned_section());
        page.push(self.appearance_section());
        page.push(self.advanced_section());
        page.push(about_entry());
        settings::view_column(page).spacing(space.space_m).into()
    }

    fn number<'a>(&self, field: NumField) -> Element<'a, Message> {
        let config = self.store.config();
        let value = field.get(config);
        // The spin button needs its value inside its bounds; a value the file
        // holds outside the usual range widens them instead of being clamped.
        let (min, max) = field.range(config);
        widget::spin_button(
            value.to_string(),
            value,
            field.step(config),
            min.min(value),
            max.max(value),
            move |value| Message::Number(field, value),
        )
        .into()
    }

    fn switcher_section(&self) -> Element<'_, Message> {
        let config = self.store.config();
        let layout = widget::dropdown(
            model::LAYOUT_NAMES.as_slice(),
            Some(model::layout_index(config.style)),
            Message::Layout,
        );
        let unit = widget::dropdown(
            WidthUnit::NAMES.as_slice(),
            Some(model::width_unit(config.window.max_width).index()),
            Message::WidthUnit,
        );
        settings::section()
            .title("Switcher")
            .add(settings::item("Layout", layout))
            .add(
                settings::item_row(vec![
                    widget::column::with_children(vec![
                        widget::text::body("Max width").into(),
                        widget::text::caption("Share of the screen, or a fixed width in pixels").into(),
                    ])
                    .width(Length::Fill)
                    .into(),
                    unit.into(),
                    self.number(NumField::MaxWidth),
                ])
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .add(settings::item(
                "Blur behind switcher",
                widget::toggler(config.window.blur).on_toggle(Message::Blur),
            ))
            .add(
                settings::item_row(vec![
                    widget::column::with_children(vec![
                        widget::text::body("Show delay (ms)").into(),
                        widget::text::caption("A quicker Alt+Tab switches without showing Faro").into(),
                    ])
                    .width(Length::Fill)
                    .into(),
                    self.number(NumField::ShowDelay),
                ])
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .into()
    }

    fn pinned_section(&self) -> Element<'_, Message> {
        let last = self.pinned_rows.len().saturating_sub(1);
        let mut section = settings::section().title("Pinned apps");
        for (i, pin) in self.pinned_rows.iter().enumerate() {
            section = section.add(
                widget::row::with_capacity(6)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(app_icon(pin.icon.as_deref()))
                    .push(widget::text::body(pin.name.as_str()).width(Length::Fill))
                    .push(
                        widget::button::icon(widget::icon::from_name("go-up-symbolic"))
                            .on_press_maybe((i > 0).then_some(Message::Pin(PinOp::Up(pin.app_id.clone())))),
                    )
                    .push(
                        widget::button::icon(widget::icon::from_name("go-down-symbolic"))
                            .on_press_maybe((i < last).then_some(Message::Pin(PinOp::Down(pin.app_id.clone())))),
                    )
                    .push(
                        widget::button::icon(widget::icon::from_name("edit-delete-symbolic"))
                            .on_press(Message::Pin(PinOp::Remove(pin.app_id.clone()))),
                    ),
            );
        }
        if self.pinned_rows.is_empty() {
            section = section.add(widget::text::caption("No pinned apps."));
        }
        section
            .add(widget::button::standard("Add app").on_press(Message::OpenPicker))
            .into()
    }

    fn picker_view(&self, query: &str) -> Element<'_, Message> {
        let mut list = widget::column::with_capacity(32).spacing(4);
        let found = model::matching_apps(&self.apps, query, &self.store.config().pinned);
        for app in &found {
            let row = widget::row::with_capacity(2)
                .spacing(8)
                .align_y(Alignment::Center)
                .push(app_icon(app.icon.as_deref()))
                .push(widget::text::body(app.name.as_str()));
            list = list.push(
                widget::button::custom(row)
                    .class(cosmic::theme::Button::MenuItem)
                    .width(Length::Fill)
                    .on_press(Message::PickApp(app.app_id.clone())),
            );
        }
        // Back and the search field stay put; only the list scrolls.
        let head = widget::column::with_children(vec![
            widget::row::with_children(vec![
                widget::button::standard("Back").on_press(Message::ClosePicker).into(),
                widget::text::title3("Add app").into(),
            ])
            .spacing(12)
            .align_y(Alignment::Center)
            .into(),
            widget::search_input("Search apps", query.to_owned())
                .id(SEARCH_FIELD.clone())
                .on_input(Message::PickerQuery)
                .into(),
        ])
        .spacing(12);
        let found: Element<'_, Message> = if found.is_empty() {
            widget::text::body("No apps found").into()
        } else {
            list.into()
        };
        widget::column::with_children(vec![
            centered(head.into()),
            widget::scrollable(centered(found)).height(Length::Fill).into(),
        ])
        .into()
    }

    fn appearance_section(&self) -> Element<'_, Message> {
        let mut section = settings::section().title("Appearance");
        for field in NumField::APPEARANCE {
            section = section.add(settings::item(field.label(), self.number(field)));
        }
        section.into()
    }

    fn alt_tab_section(&self) -> Element<'_, Message> {
        let mut section = settings::section().title("Alt+Tab").add(
            settings::item_row(vec![
                widget::column::with_children(vec![
                    widget::text::body("Use Faro for Alt+Tab").into(),
                    widget::text::caption("Also starts Faro at login").into(),
                ])
                .width(Length::Fill)
                .into(),
                widget::toggler(self.bound).on_toggle(Message::AltTab).into(),
            ])
            .align_y(Alignment::Center),
        );
        if let Some(note) = &self.alt_tab_note {
            section = section.add(widget::text::caption(note.as_str()));
        }
        section.into()
    }

    fn advanced_section(&self) -> Element<'_, Message> {
        let backend = widget::dropdown(
            model::GRAPHICS_NAMES.as_slice(),
            Some(model::graphics_index(self.store.config().render_backend)),
            Message::Backend,
        );
        settings::section()
            .title("Advanced")
            .add(
                settings::item_row(vec![
                    widget::column::with_children(vec![
                        widget::text::body("Graphics").into(),
                        widget::text::caption("Restarts Faro").into(),
                    ])
                    .width(Length::Fill)
                    .into(),
                    backend.into(),
                ])
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .add(settings::item(
                "Reset to defaults",
                widget::button::standard("Reset").on_press(Message::Reset),
            ))
            .into()
    }
}

/// The last row of the page: opens and closes the About drawer.
fn about_entry<'a>() -> Element<'a, Message> {
    settings::section()
        .add(widget::list::button(widget::text::body(format!("About {NAME}…"))).on_press(Message::ToggleAbout))
        .into()
}

/// An app's icon, or blank space of the same size when it has none.
fn app_icon<'a>(path: Option<&Path>) -> Element<'a, Message> {
    match path {
        Some(path) => widget::icon(widget::icon::from_path(path.to_path_buf()))
            .size(ICON_SIZE)
            .into(),
        None => widget::Space::new().width(ICON_SIZE).height(ICON_SIZE).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::Application as _;

    fn app(dir: &Path) -> App {
        App {
            core: Core::default(),
            store: Store::open(Some(dir.join("faro.toml"))),
            apps: Vec::new(),
            pinned_rows: Vec::new(),
            picker: None,
            bound: false,
            alt_tab_note: None,
            about: about(),
            toasts: Toasts::new(|_| Message::CloseToast),
            toast_number: 0,
            removed: Vec::new(),
            scrolled: 0.0,
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str, config: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("faro-settings-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("faro.toml"), config).unwrap();
            TempDir(dir)
        }

        fn config(&self) -> String {
            std::fs::read_to_string(self.0.join("faro.toml")).unwrap()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MINE: &str = "style = \"fan\"\npinned = [\"a\", \"b\"]\n";

    #[test]
    fn reset_can_be_undone_from_its_toast() {
        let dir = TempDir::new("undo", MINE);
        let mut app = app(&dir.0);
        app.rebuild_pinned_rows();

        let _ = app.update(Message::Reset);
        assert!(app.pinned_rows.is_empty());
        assert!(app.store.reset_pending());

        let _ = app.update(Message::UndoReset);
        assert_eq!(dir.config(), MINE);
        assert_eq!(app.pinned_rows.len(), 2);
        assert!(!app.store.reset_pending());
    }

    #[test]
    fn closing_the_toast_or_its_time_running_out_keeps_the_reset() {
        let dir = TempDir::new("expire", MINE);
        let mut app = app(&dir.0);

        let _ = app.update(Message::Reset);
        let first = app.toast_number;
        let _ = app.update(Message::Reset);
        let _ = app.update(Message::ToastExpired(first));
        assert!(app.store.reset_pending(), "an older toast's timer is ignored");
        let _ = app.update(Message::ToastExpired(app.toast_number));
        assert!(!app.store.reset_pending());
        assert!(!dir.config().contains("pinned"));

        std::fs::write(dir.0.join("faro.toml"), MINE).unwrap();
        let _ = app.update(Message::Reset);
        let _ = app.update(Message::CloseToast);
        assert!(!app.store.reset_pending());
    }

    fn pinned(app: &App) -> Vec<&str> {
        app.pinned_rows.iter().map(|row| row.app_id.as_str()).collect()
    }

    #[test]
    fn removed_pins_come_back_to_their_places_from_the_toast() {
        let dir = TempDir::new("unpin", "pinned = [\"a\", \"b\", \"c\"]\n");
        let mut app = app(&dir.0);
        app.rebuild_pinned_rows();

        let _ = app.update(Message::Pin(PinOp::Remove("b".into())));
        assert_eq!(pinned(&app), ["a", "c"]);
        let _ = app.update(Message::Pin(PinOp::Remove("a".into())));
        let _ = app.update(Message::UndoRemove);
        assert_eq!(pinned(&app), ["a", "c"]);
        let _ = app.update(Message::UndoRemove);
        assert_eq!(pinned(&app), ["a", "b", "c"]);
        assert_eq!(dir.config(), "pinned = [\"a\", \"b\", \"c\"]\n");
    }

    #[test]
    fn a_removed_pin_stays_removed_once_its_toast_is_gone() {
        let dir = TempDir::new("unpin-gone", MINE);
        let mut app = app(&dir.0);
        app.rebuild_pinned_rows();

        let _ = app.update(Message::Pin(PinOp::Remove("a".into())));
        let first = app.toast_number;
        let _ = app.update(Message::Pin(PinOp::Remove("b".into())));
        let _ = app.update(Message::ToastExpired(first));
        let _ = app.update(Message::UndoRemove);
        assert_eq!(pinned(&app), ["b"], "an older toast's timer is ignored");

        let _ = app.update(Message::CloseToast);
        let _ = app.update(Message::UndoRemove);
        assert_eq!(pinned(&app), ["b"]);
    }

    #[test]
    fn escape_closes_the_drawer_first_and_then_add_app() {
        let mut app = app(Path::new("/nonexistent"));
        let _ = app.update(Message::OpenPicker);
        let _ = app.update(Message::ToggleAbout);

        let _ = app.on_escape();
        assert!(!app.core.show_context());
        assert!(app.picker.is_some());

        let _ = app.on_escape();
        assert!(app.picker.is_none());
    }

    #[test]
    fn the_about_entry_opens_and_closes_the_drawer() {
        let mut app = app(Path::new("/nonexistent"));
        assert!(!app.core.show_context());
        let _ = app.update(Message::ToggleAbout);
        assert!(app.core.show_context());
        let _ = app.update(Message::ToggleAbout);
        assert!(!app.core.show_context());
        let _ = app.update(Message::ToggleAbout);
        let _ = app.on_escape();
        assert!(!app.core.show_context());
    }

    #[test]
    fn about_shows_the_workspace_version() {
        let manifest: toml::Table = toml::from_str(include_str!("../../Cargo.toml")).unwrap();
        let version = manifest["workspace"]["package"]["version"].as_str().unwrap();
        let shown = format!("{:?}", about());
        assert!(shown.contains(&format!("version: Some({version:?})")), "{shown}");
    }
}
