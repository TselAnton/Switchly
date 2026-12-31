use switchly_rules::display::{Display, Rect, Tile};

pub struct Screen {
    pub display: Display,
    pub hz: u32,
    pub primary: bool,
    pub active: bool,
    pub present: bool,
}

pub struct Pair {
    pub pc: [Screen; 2],
    pub laptop: [Screen; 2],
    pub saved: Vec<Tile>,
}

impl Pair {
    pub fn resolve(&self, tile: &Tile) -> Option<Rect> {
        let screens = match tile.peer.as_str() {
            "local" => &self.pc,
            "laptop" => &self.laptop,
            _ => return None,
        };
        Some(
            screens
                .iter()
                .find(|s| s.present && s.active && s.display.id == tile.id)?
                .display
                .rect,
        )
    }
}

pub fn work() -> Pair {
    let screen = |id: &str, number, x, w, h, dpi, hz| Screen {
        display: Display {
            id: id.into(),
            number,
            rect: Rect { x, y: 0, w, h },
            dpi,
            rotation: u32::from(h > w),
        },
        hz,
        primary: x == 0,
        active: true,
        present: true,
    };
    let pc = [
        screen("pc-B", 1, 0, 2560, 1440, 120, 144),
        screen("pc-C", 2, -1080, 1080, 1920, 96, 60),
    ];
    let laptop = [
        screen("laptop-A", 1, 0, 1920, 1080, 144, 60),
        screen("laptop-B", 2, 1920, 2560, 1440, 120, 144),
    ];
    let tile = |peer: &str, s: &Screen, x| Tile {
        peer: peer.into(),
        id: s.display.id.clone(),
        native: s.display.rect,
        area: Rect {
            x,
            ..s.display.rect
        },
    };
    let saved = vec![
        tile("laptop", &laptop[0], 0),
        tile("laptop", &laptop[1], 1920),
        tile("local", &pc[1], 4480),
    ];
    Pair { pc, laptop, saved }
}
