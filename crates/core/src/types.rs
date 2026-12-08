// Normalised to 0.0..=1.0, origin at the bottom-left corner as on macOS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchPoint {
    pub x: f32,
    pub y: f32,
}

impl TouchPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

// A trackpad reports at most ten contacts in one frame.
pub const MAX_CONTACTS: usize = 10;

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    points: [TouchPoint; MAX_CONTACTS],
    count: u8,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            points: [TouchPoint::new(0.0, 0.0); MAX_CONTACTS],
            count: 0,
        }
    }
}

impl Frame {
    pub fn push(&mut self, point: TouchPoint) {
        if (self.count as usize) < MAX_CONTACTS {
            self.points[self.count as usize] = point;
            self.count += 1;
        }
    }

    pub fn points(&self) -> &[TouchPoint] {
        &self.points[..self.count as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

    pub const fn key(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Side::Top => "Top",
            Side::Right => "Right",
            Side::Bottom => "Bottom",
            Side::Left => "Left",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Side::Top => 0,
            Side::Right => 1,
            Side::Bottom => 2,
            Side::Left => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None,
    Volume,
    DisplayBrightness,
    KeyboardBrightness,
}

impl Action {
    pub const ALL: [Action; 4] = [
        Action::None,
        Action::Volume,
        Action::DisplayBrightness,
        Action::KeyboardBrightness,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Action::None => "none",
            Action::Volume => "volume",
            Action::DisplayBrightness => "displayBrightness",
            Action::KeyboardBrightness => "keyboardBrightness",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Action::ALL.into_iter().find(|action| action.key() == key)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Action::None => "Nothing",
            Action::Volume => "Volume",
            Action::DisplayBrightness => "Display brightness",
            Action::KeyboardBrightness => "Keyboard brightness",
        }
    }

    // macOS moves volume and keyboard brightness in steps of one sixteenth.
    pub const fn step_count(self) -> i32 {
        match self {
            Action::Volume | Action::KeyboardBrightness => 16,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SwipeEvent {
    Began(Side),
    Changed(Side, f32),
    Ended(Side),
    Cancelled,
}
