use engine::{Language, Toggle};

use super::Switch;

pub const WIDTH: i32 = 680;
const MINIMUM_HEIGHT: i32 = 444;
const SIDEBAR: i32 = 190;
const CONTENT_LEFT: i32 = 202;
const CONTENT_WIDTH: i32 = WIDTH - CONTENT_LEFT - 24;
const HEADING_HEIGHT: i32 = 32;
const ROWS_TOP: i32 = 44;
const ROW_HEIGHT: i32 = 58;
const ROW_GAP: i32 = 6;
const TILE_HEIGHT: i32 = 72;
const BOTTOM_MARGIN: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Languages,
    Privacy,
    Statistics,
}

impl Page {
    pub const ALL: [Self; 4] = [
        Self::General,
        Self::Languages,
        Self::Privacy,
        Self::Statistics,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Languages => "Languages",
            Self::Privacy => "Privacy",
            Self::Statistics => "Statistics",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Languages => "Languages",
            Self::Privacy => "Privacy and data",
            Self::Statistics => "Statistics and about",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    CheckForUpdates,
    ExportWords,
    ResetWords,
    EditConfig,
    Reload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Nav(Page),
    Heading,
    Switch(Switch),
    Action(Command),
    Button(Command),
    Stat(usize),
}

#[derive(Debug, Clone)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: i32,
    pub role: Role,
    pub page: Option<Page>,
    pub label: String,
    pub area: Area,
}

#[derive(Default)]
struct Builder {
    items: Vec<Item>,
}

impl Builder {
    fn add(&mut self, role: Role, page: Option<Page>, label: impl Into<String>, area: Area) {
        let id = 100 + self.items.len() as i32;
        self.items.push(Item {
            id,
            role,
            page,
            label: label.into(),
            area,
        });
    }

    fn row(&mut self, page: Page, index: usize, role: Role, label: impl Into<String>) {
        let top = ROWS_TOP + index as i32 * (ROW_HEIGHT + ROW_GAP);
        self.add(role, Some(page), label, content(top, ROW_HEIGHT));
    }
}

fn content(top: i32, height: i32) -> Area {
    Area {
        left: CONTENT_LEFT,
        top,
        width: CONTENT_WIDTH,
        height,
    }
}

pub fn items() -> Vec<Item> {
    let mut builder = Builder::default();
    for (index, page) in Page::ALL.into_iter().enumerate() {
        let area = Area {
            left: 8,
            top: 8 + index as i32 * 40,
            width: SIDEBAR - 16,
            height: 36,
        };
        builder.add(Role::Nav(page), None, page.title(), area);
    }
    for page in Page::ALL {
        builder.add(
            Role::Heading,
            Some(page),
            page.heading(),
            content(4, HEADING_HEIGHT),
        );
        match page {
            Page::General => general(&mut builder),
            Page::Languages => languages(&mut builder),
            Page::Privacy => privacy(&mut builder),
            Page::Statistics => statistics(&mut builder),
        }
    }
    builder.items
}

fn general(builder: &mut Builder) {
    let rows = [
        (Switch::Config(Toggle::Enabled), "Show suggestions"),
        (Switch::Autostart, "Start with Windows"),
        (Switch::Config(Toggle::CheckForUpdates), "Automatic updates"),
        (
            Switch::Config(Toggle::TypoCorrection),
            "Offer typo corrections",
        ),
    ];
    for (index, (switch, label)) in rows.into_iter().enumerate() {
        builder.row(Page::General, index, Role::Switch(switch), label);
    }
}

fn languages(builder: &mut Builder) {
    builder.row(
        Page::Languages,
        0,
        Role::Switch(Switch::Config(Toggle::BaseDictionary)),
        "Built-in dictionaries",
    );
    for (index, language) in Language::all().enumerate() {
        builder.row(
            Page::Languages,
            index + 1,
            Role::Switch(Switch::Language(language)),
            language.name(),
        );
    }
}

fn privacy(builder: &mut Builder) {
    let rows = [
        (
            Role::Switch(Switch::Config(Toggle::Learn)),
            "Learn from my typing",
        ),
        (
            Role::Switch(Switch::Config(Toggle::EncryptModel)),
            "Encrypt learned words",
        ),
        (Role::Action(Command::ExportWords), "Export learned words"),
        (Role::Action(Command::ResetWords), "Reset learned words"),
    ];
    for (index, (role, label)) in rows.into_iter().enumerate() {
        builder.row(Page::Privacy, index, role, label);
    }
}

fn statistics(builder: &mut Builder) {
    let tile_width = (CONTENT_WIDTH - ROW_GAP) / 2;
    for index in 0..4 {
        let area = Area {
            left: CONTENT_LEFT + (index % 2) as i32 * (tile_width + ROW_GAP),
            top: ROWS_TOP + (index / 2) as i32 * (TILE_HEIGHT + ROW_GAP),
            width: tile_width,
            height: TILE_HEIGHT,
        };
        builder.add(Role::Stat(index), Some(Page::Statistics), "", area);
    }
    let version_top = ROWS_TOP + 2 * (TILE_HEIGHT + ROW_GAP);
    builder.add(
        Role::Action(Command::CheckForUpdates),
        Some(Page::Statistics),
        concat!("Version ", env!("CARGO_PKG_VERSION")),
        content(version_top, ROW_HEIGHT),
    );
    let buttons = [
        (Command::EditConfig, "Edit config file", 0),
        (Command::Reload, "Reload settings", 148),
    ];
    for (command, label, offset) in buttons {
        let area = Area {
            left: CONTENT_LEFT + offset,
            top: version_top + ROW_HEIGHT + ROW_GAP + 2,
            width: 140,
            height: 32,
        };
        builder.add(Role::Button(command), Some(Page::Statistics), label, area);
    }
}

pub fn height(items: &[Item]) -> i32 {
    items
        .iter()
        .map(|item| item.area.top + item.area.height + BOTTOM_MARGIN)
        .fold(MINIMUM_HEIGHT, i32::max)
}
