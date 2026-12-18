//! Faro's settings window. Every control writes its key to `faro.toml` as soon
//! as it changes; the daemon watches the file and reloads.

mod model;

use std::path::PathBuf;

use cosmic::{
    Element,
    app::{Core, Settings, Task},
    iced::{Alignment, Length, Size},
    widget::{self, settings},
};
use faro::{
    config_worker::{self, Config},
    icon_helper::IconHelper,
    launch, setup,
};
use cosmic::ApplicationExt as _;
use model::{AppChoice, NumField};

const APP_ID: &str = "io.github.prestonbrown.FaroSettings";
const ICON_SIZE: u16 = 28;

fn main() -> cosmic::iced::Result {
    let settings = Settings::default()
        .size(Size::new(640.0, 760.0))
        .size_limits(cosmic::iced::Limits::NONE.min_width(420.0).min_height(360.0));
    cosmic::app::run::<App>(settings, ())
}

#[derive(Debug, Clone)]
enum Message {
    Layout(usize),
    Blur(bool),
    Number(NumField, i32),
    Backend(usize),
    PinUp(usize),
    PinDown(usize),
    PinRemove(usize),
    OpenPicker,
    ClosePicker,
    PickerQuery(String),
    PickApp(String),
    AltTab(bool),
    Reset,
    ShowSwitcher,
}

struct App {
    core: Core,
    path: Option<PathBuf>,
    config: Config,
    apps: Vec<AppChoice>,
    /// The "Add app" search text while the picker is open.
    picker: Option<String>,
    bound: bool,
    /// What went wrong with the last write or action.
    error: Option<String>,
}

impl App {
    /// Writes one key; a failure is shown at the top of the window.
    fn write(&mut self, keys: &[&str], value: toml_edit::Value) {
        let Some(path) = &self.path else {
            self.error = Some("No config directory: set XDG_CONFIG_HOME or HOME.".into());
            return;
        };
        self.error = config_worker::set_config_value(path, keys, value)
            .err()
            .map(|err| format!("{err:#}"));
    }

    fn write_pinned(&mut self) {
        let pinned: toml_edit::Array = self.config.pinned.iter().map(String::as_str).collect();
        self.write(&["pinned"], pinned.into());
    }

    fn reload(&mut self) {
        if let Some(path) = &self.path {
            match config_worker::load_config(path) {
                Ok(config) => self.config = config,
                Err(err) => self.error = Some(format!("{err:#}")),
            }
        }
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _flags: ()) -> (Self, Task<Message>) {
        core.set_header_title("Faro Settings".into());
        let path = config_worker::config_file_path();
        let mut app = App {
            core,
            path,
            config: Config::default(),
            apps: IconHelper::installed_entries()
                .iter()
                .map(|entry| AppChoice {
                    app_id: entry.app_id().to_owned(),
                    name: entry.name().unwrap_or(entry.app_id()).to_owned(),
                })
                .collect(),
            picker: None,
            bound: setup::is_bound_for_user(),
            error: None,
        };
        app.reload();
        let title = app.set_window_title("Faro Settings".into(), app.core.main_window_id().unwrap());
        (app, title)
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        vec![
            widget::button::standard("Show switcher")
                .on_press(Message::ShowSwitcher)
                .into(),
        ]
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Layout(index) => {
                if let (Some(style), Some(path)) = (model::layout_at(index), self.path.clone()) {
                    self.error = config_worker::save_style(&path, style)
                        .err()
                        .map(|err| format!("{err:#}"));
                    self.config.style = style;
                }
            }
            Message::Blur(on) => {
                self.config.window.blur = on;
                self.write(&["window", "blur"], on.into());
            }
            Message::Number(field, value) => {
                field.set(&mut self.config, value);
                let (keys, value) = field.edit(&self.config);
                self.write(keys, value);
            }
            Message::Backend(index) => {
                if let Some(backend) = model::backend_at(index) {
                    self.config.render_backend = backend;
                    self.write(&["render_backend"], model::backend_name(backend).into());
                }
            }
            Message::PinUp(i) => {
                if model::move_up(&mut self.config.pinned, i) {
                    self.write_pinned();
                }
            }
            Message::PinDown(i) => {
                if model::move_down(&mut self.config.pinned, i) {
                    self.write_pinned();
                }
            }
            Message::PinRemove(i) => {
                if model::remove(&mut self.config.pinned, i) {
                    self.write_pinned();
                }
            }
            Message::OpenPicker => self.picker = Some(String::new()),
            Message::ClosePicker => self.picker = None,
            Message::PickerQuery(query) => self.picker = Some(query),
            Message::PickApp(app_id) => {
                if model::add(&mut self.config.pinned, &app_id) {
                    self.write_pinned();
                }
                self.picker = None;
            }
            Message::AltTab(on) => {
                let result = if on { setup::install() } else { setup::uninstall() };
                self.error = result.err().map(|err| format!("{err:#}"));
                self.bound = setup::is_bound_for_user();
            }
            Message::Reset => {
                if let Some(path) = &self.path {
                    self.error = config_worker::reset_config(path).err().map(|err| format!("{err:#}"));
                }
                self.config = Config::default();
                self.reload();
            }
            Message::ShowSwitcher => {
                self.error = launch::spawn_program("faro", &["show", "--stay-open"])
                    .err()
                    .map(|err| format!("{err:#}"));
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
        if let Some(error) = &self.error {
            page.push(widget::warning(error.clone()).into());
        }
        page.push(self.switcher_section());
        page.push(self.pinned_section());
        page.push(self.appearance_section());
        page.push(self.alt_tab_section());
        page.push(self.advanced_section());
        settings::view_column(page).spacing(space.space_m).into()
    }

    fn number<'a>(&self, field: NumField) -> Element<'a, Message> {
        let (min, max) = field.range();
        widget::spin_button(
            field.get(&self.config).to_string(),
            field.get(&self.config),
            field.step(),
            min,
            max,
            move |value| Message::Number(field, value),
        )
        .into()
    }

    fn switcher_section(&self) -> Element<'_, Message> {
        let layout = widget::dropdown(
            model::LAYOUT_NAMES.as_slice(),
            Some(model::layout_index(self.config.style)),
            Message::Layout,
        );
        settings::section()
            .title("Switcher")
            .add(settings::item("Layout", layout))
            .add(
                settings::item_row(vec![
                    widget::column::with_children(vec![
                        widget::text::body("Max width").into(),
                        widget::text::caption("1\u{2013}100 is a percentage of the screen; above 100 is pixels")
                            .into(),
                    ])
                    .width(Length::Fill)
                    .into(),
                    self.number(NumField::MaxWidth),
                ])
                .align_y(Alignment::Center),
            )
            .add(settings::item(
                "Blur behind switcher",
                widget::toggler(self.config.window.blur).on_toggle(Message::Blur),
            ))
            .into()
    }

    fn pinned_section(&self) -> Element<'_, Message> {
        let last = self.config.pinned.len().saturating_sub(1);
        let mut section = settings::section().title("Pinned apps");
        for (i, app_id) in self.config.pinned.iter().enumerate() {
            let (name, icon) = self.describe(app_id);
            let mut row = widget::row::with_capacity(6).spacing(8).align_y(Alignment::Center);
            row = match icon {
                Some(path) => row.push(
                    widget::icon(widget::icon::from_path(path))
                        .size(ICON_SIZE),
                ),
                None => row.push(widget::Space::new().width(ICON_SIZE).height(ICON_SIZE)),
            };
            row = row.push(widget::text::body(name).width(Length::Fill));
            row = row.push(
                widget::button::icon(widget::icon::from_name("go-up-symbolic"))
                    .on_press_maybe((i > 0).then_some(Message::PinUp(i))),
            );
            row = row.push(
                widget::button::icon(widget::icon::from_name("go-down-symbolic"))
                    .on_press_maybe((i < last).then_some(Message::PinDown(i))),
            );
            row = row.push(
                widget::button::icon(widget::icon::from_name("edit-delete-symbolic"))
                    .on_press(Message::PinRemove(i)),
            );
            section = section.add(row);
        }
        if self.config.pinned.is_empty() {
            section = section.add(widget::text::caption("No pinned apps."));
        }
        section
            .add(
                widget::button::standard("Add app").on_press(Message::OpenPicker),
            )
            .into()
    }

    /// Display name and icon file for a pinned app id; the id itself when
    /// no desktop entry matches.
    fn describe(&self, app_id: &str) -> (String, Option<PathBuf>) {
        let name = IconHelper::desktop_entry_for_app_id(app_id)
            .and_then(|entry| entry.name().map(str::to_owned))
            .unwrap_or_else(|| app_id.to_owned());
        (name, IconHelper::icon_path_for_app_id(app_id))
    }

    fn picker_view(&self, query: &str) -> Element<'_, Message> {
        let mut list = widget::column::with_capacity(32).spacing(4);
        for app in model::matching_apps(&self.apps, query, &self.config.pinned) {
            let mut row = widget::row::with_capacity(2).spacing(8).align_y(Alignment::Center);
            row = match IconHelper::icon_path_for_app_id(&app.app_id) {
                Some(path) => row.push(widget::icon(widget::icon::from_path(path)).size(ICON_SIZE)),
                None => row.push(widget::Space::new().width(ICON_SIZE).height(ICON_SIZE)),
            };
            row = row.push(widget::text::body(app.name.clone()));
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
        settings::section()
            .title("Alt+Tab")
            .add(settings::item(
                "Use Faro for Alt+Tab",
                widget::toggler(self.bound).on_toggle(Message::AltTab),
            ))
            .into()
    }

    fn advanced_section(&self) -> Element<'_, Message> {
        let backend = widget::dropdown(
            model::BACKEND_NAMES.as_slice(),
            Some(model::backend_index(self.config.render_backend)),
            Message::Backend,
        );
        settings::section()
            .title("Advanced")
            .add(settings::item("Render backend", backend))
            .add(settings::item(
                "Reset to defaults",
                widget::button::destructive("Reset").on_press(Message::Reset),
            ))
            .into()
    }
}
