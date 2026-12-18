//! Faro's settings window. Every control writes its key to `faro.toml` as soon
//! as it changes; the daemon watches the file and reloads.

mod model;

use std::{path::{Path, PathBuf}, time::Duration};

use anyhow::Context;

use cosmic::{
    Element,
    app::{Core, Settings, Task},
    iced::{Alignment, Length, Size},
    widget::{self, settings},
};
use faro::{
    config_worker,
    icon_helper::IconHelper,
    launch, setup,
};
use cosmic::ApplicationExt as _;
use model::{AppChoice, NumField, PinOp, Store, WidthUnit};

const APP_ID: &str = "io.github.prestonbrown.Faro";
const ICON_SIZE: u16 = 28;
/// How often the file is checked for edits made elsewhere.
const FILE_POLL: Duration = Duration::from_secs(1);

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
    ShowSwitcher,
    /// `faro show` finished; the text is why it failed.
    ShowSwitcherDone(Option<String>),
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
                name: IconHelper::desktop_entry_for_app_id(app_id)
                    .and_then(|entry| entry.name().map(str::to_owned))
                    .unwrap_or_else(|| app_id.clone()),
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

    fn set_alt_tab(&mut self, on: bool) {
        self.alt_tab_note = None;
        let result = if on {
            launch::find_program(
                "faro",
                std::env::current_exe().ok().as_deref(),
                std::env::var_os("PATH").as_deref(),
                Path::is_file,
            )
            .context("faro is not installed (looked next to faro-settings and on PATH)")
            .and_then(|exe| setup::install_with(&exe))
            .map(|report| {
                if report.alt_tab_taken_by_other {
                    self.alt_tab_note =
                        Some("Alt+Tab is bound to another program. Faro left it alone.".into());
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
    const APP_ID: &'static str = APP_ID;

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
                    name: entry.name().unwrap_or(entry.app_id()).to_owned(),
                    icon: None,
                })
                .collect(),
            pinned_rows: Vec::new(),
            picker: None,
            bound: setup::is_bound_for_user(),
            alt_tab_note: None,
        };
        app.rebuild_pinned_rows();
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
        (app, Task::batch([title, icons]))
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
                if let Some(backend) = model::backend_at(index) {
                    self.edit(|store| store.set_backend(backend));
                }
            }
            Message::Pin(op) => self.edit(|store| store.pins(op)),
            Message::IconsResolved(icons) => model::fill_icons(&mut self.apps, icons),
            Message::OpenPicker => self.picker = Some(String::new()),
            Message::ClosePicker => self.picker = None,
            Message::PickerQuery(query) => self.picker = Some(query),
            Message::PickApp(app_id) => {
                self.edit(|store| store.pins(PinOp::Add(app_id)));
                self.picker = None;
            }
            Message::AltTab(on) => self.set_alt_tab(on),
            Message::Reset => self.edit(Store::reset),
            Message::ShowSwitcher => {
                return cosmic::task::future(async {
                    let result = tokio::task::spawn_blocking(|| {
                        launch::run_program("faro", &["show", "--stay-open"])
                    })
                    .await;
                    Message::ShowSwitcherDone(match result {
                        Ok(Ok(())) => None,
                        Ok(Err(err)) => Some(format!("{err:#}")),
                        Err(err) => Some(err.to_string()),
                    })
                });
            }
            Message::ShowSwitcherDone(error) => self.store.report(error),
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
            None => self.settings_view(),
        };
        let page = widget::column::with_children(vec![page])
            .max_width(720)
            .padding([0, 16, 16, 16]);
        widget::scrollable(widget::container(page).center_x(Length::Fill)).into()
    }
}

impl App {
    fn settings_view(&self) -> Element<'_, Message> {
        let space = cosmic::theme::spacing();
        let mut page = vec![];
        if let Some(error) = self.store.banner() {
            page.push(widget::warning(error.to_owned()).into());
        }
        page.push(self.switcher_section());
        page.push(self.pinned_section());
        page.push(self.appearance_section());
        page.push(self.alt_tab_section());
        page.push(self.advanced_section());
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
                        widget::text::caption("Share of the screen, or a fixed width in pixels")
                            .into(),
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
                        widget::text::caption("A quicker Alt+Tab switches without showing Faro")
                            .into(),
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
        for app in model::matching_apps(&self.apps, query, &self.store.config().pinned) {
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
        widget::column::with_children(vec![
            widget::row::with_children(vec![
                widget::button::standard("Back").on_press(Message::ClosePicker).into(),
                widget::text::title3("Add app").into(),
            ])
            .spacing(12)
            .align_y(Alignment::Center)
            .into(),
            widget::search_input("Search apps", query.to_owned())
                .on_input(Message::PickerQuery)
                .into(),
            list.into(),
        ])
        .spacing(12)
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
        let mut section = settings::section().title("Alt+Tab").add(settings::item_row(vec![
            widget::column::with_children(vec![
                widget::text::body("Use Faro for Alt+Tab").into(),
                widget::text::caption("Also starts Faro at login").into(),
            ])
            .width(Length::Fill)
            .into(),
            widget::toggler(self.bound).on_toggle(Message::AltTab).into(),
        ])
        .align_y(Alignment::Center));
        if let Some(note) = &self.alt_tab_note {
            section = section.add(widget::text::caption(note.as_str()));
        }
        section.into()
    }

    fn advanced_section(&self) -> Element<'_, Message> {
        let backend = widget::dropdown(
            model::BACKEND_NAMES.as_slice(),
            Some(model::backend_index(self.store.config().render_backend)),
            Message::Backend,
        );
        settings::section()
            .title("Advanced")
            .add(
                settings::item_row(vec![
                    widget::column::with_children(vec![
                        widget::text::body("Render backend").into(),
                        widget::text::caption("Takes effect the next time Faro starts").into(),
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
                widget::button::destructive("Reset").on_press(Message::Reset),
            ))
            .into()
    }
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
