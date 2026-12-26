use engine::{Language, Toggle};

use super::Switch;

const WIDTH: i32 = 680;
const HEIGHT: i32 = 444;
const SIDEBAR: i32 = 190;
const CONTENT_LEFT: i32 = 202;
const CONTENT_MARGIN: i32 = 24;
const MAXIMUM_CONTENT_WIDTH: i32 = 720;
const SIDEBAR_BUTTON_HEIGHT: i32 = 32;
const HEADING_HEIGHT: i32 = 32;
const ROWS_TOP: i32 = 44;
const ROW_HEIGHT: i32 = 58;
const ROW_GAP: i32 = 6;
const TILE_HEIGHT: i32 = 72;
const BOTTOM_MARGIN: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub const DEFAULT: Self = Self {
        width: WIDTH,
        height: HEIGHT,
    };
}

#[derive(Clone, Copy)]
struct Column {
    left: i32,
    width: i32,
}

impl Column {
    fn new(window_width: i32) -> Self {
        let available = window_width - CONTENT_LEFT - CONTENT_MARGIN;
        let width = available.min(MAXIMUM_CONTENT_WIDTH);
        Self {
            left: CONTENT_LEFT + (available - width) / 2,
            width,
        }
    }

    fn area(self, top: i32, height: i32) -> Area {
        Area {
            left: self.left,
            top,
            width: self.width,
            height,
        }
    }
}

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
            Self::Privacy => "Privacy and data",
            other => other.title(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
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
    Update,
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

struct Builder {
    items: Vec<Item>,
    column: Column,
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
        self.add(role, Some(page), label, self.column.area(top, ROW_HEIGHT));
    }
}

pub fn items() -> Vec<Item> {
    items_for(Size::DEFAULT)
}

pub fn items_for(size: Size) -> Vec<Item> {
    let size = Size {
        width: size.width.max(WIDTH),
        height: size.height.max(HEIGHT),
    };
    let mut builder = Builder {
        items: Vec::new(),
        column: Column::new(size.width),
    };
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
        let heading = builder.column.area(4, HEADING_HEIGHT);
        builder.add(Role::Heading, Some(page), page.heading(), heading);
        match page {
            Page::General => general(&mut builder),
            Page::Languages => languages(&mut builder),
            Page::Privacy => privacy(&mut builder),
            Page::Statistics => statistics(&mut builder),
        }
    }
    let reload = Area {
        left: 8,
        top: size.height - BOTTOM_MARGIN - SIDEBAR_BUTTON_HEIGHT,
        width: SIDEBAR - 16,
        height: SIDEBAR_BUTTON_HEIGHT,
    };
    builder.add(
        Role::Button(Command::Reload),
        None,
        "Reload settings",
        reload,
    );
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
    builder.row(
        Page::General,
        rows.len(),
        Role::Update,
        concat!("Version ", env!("CARGO_PKG_VERSION")),
    );
    builder.row(
        Page::General,
        rows.len() + 1,
        Role::Action(Command::EditConfig),
        "Config file",
    );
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
        (Role::Action(Command::ExportWords), "Export learned words"),
        (Role::Action(Command::ResetWords), "Reset learned words"),
    ];
    for (index, (role, label)) in rows.into_iter().enumerate() {
        builder.row(Page::Privacy, index, role, label);
    }
}

fn statistics(builder: &mut Builder) {
    let column = builder.column;
    let tile_width = (column.width - ROW_GAP) / 2;
    for index in 0..4 {
        let area = Area {
            left: column.left + (index % 2) as i32 * (tile_width + ROW_GAP),
            top: ROWS_TOP + (index / 2) as i32 * (TILE_HEIGHT + ROW_GAP),
            width: tile_width,
            height: TILE_HEIGHT,
        };
        builder.add(Role::Stat(index), Some(Page::Statistics), "", area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reload(items: &[Item]) -> &Item {
        items
            .iter()
            .find(|item| item.role == Role::Button(Command::Reload))
            .unwrap()
    }

    #[test]
    fn every_control_fits_the_window_at_any_size() {
        let maximized = Size {
            width: 1920,
            height: 1040,
        };
        for size in [Size::DEFAULT, maximized] {
            for item in items_for(size) {
                assert!(item.area.left + item.area.width <= size.width);
                assert!(item.area.top + item.area.height <= size.height);
            }
        }
    }

    #[test]
    fn reload_stays_at_the_bottom_of_the_sidebar_on_every_page() {
        let items = items();
        let button = reload(&items);
        assert_eq!(button.page, None);
        assert_eq!(button.area.top + button.area.height + BOTTOM_MARGIN, HEIGHT);
        assert!(button.area.left + button.area.width <= SIDEBAR);
    }

    #[test]
    fn a_wide_window_centers_a_capped_content_column() {
        let column = Column::new(1920);
        assert_eq!(column.width, MAXIMUM_CONTENT_WIDTH);
        assert_eq!(
            column.left - CONTENT_LEFT,
            1920 - CONTENT_MARGIN - column.left - column.width
        );
    }
}
