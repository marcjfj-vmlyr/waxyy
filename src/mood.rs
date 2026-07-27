#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mood {
    Calm,
    Focused,
    Energetic,
    Passionate,
    FeverDream,
}

impl Mood {
    pub const ALL: [Self; 5] = [
        Self::Calm,
        Self::Focused,
        Self::Energetic,
        Self::Passionate,
        Self::FeverDream,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Calm => "CALM",
            Self::Focused => "FOCUSED",
            Self::Energetic => "ENERGETIC",
            Self::Passionate => "PASSIONATE",
            Self::FeverDream => "FEVER DREAM",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Calm => 0,
            Self::Focused => 1,
            Self::Energetic => 2,
            Self::Passionate => 3,
            Self::FeverDream => 4,
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Calm => "slow tides / soft light",
            Self::Focused => "deep work / clear signal",
            Self::Energetic => "bright pulse / full motion",
            Self::Passionate => "hot blood / open heart",
            Self::FeverDream => "goopy indie / ambient breakcore",
        }
    }

    pub const fn search_tags(self) -> &'static str {
        match self {
            Self::Calm => "chillout relaxation",
            Self::Focused => "instrumental electronic",
            Self::Energetic => "dance electronic",
            Self::Passionate => "soul indie pop",
            Self::FeverDream => "breakcore experimental indie",
        }
    }

    pub const fn palette(self) -> Palette {
        match self {
            Self::Calm => Palette::new(
                0x74c7ec,
                0xcdd6f4,
                0x313244,
                0xfab387,
                [0x89dceb, 0x94e2d5, 0x89b4fa, 0xb4befe, 0xf2cdcd, 0xa6e3a1],
            ),
            Self::Focused => Palette::new(
                0x8bd5ca,
                0xcad3f5,
                0x363a4f,
                0xeed49f,
                [0xa6da95, 0x8bd5ca, 0x91d7e3, 0xb7bdf8, 0xf4dbd6, 0x7dc4e4],
            ),
            Self::Energetic => Palette::new(
                0xf5a97f,
                0xf4dbd6,
                0x3d3358,
                0xed8796,
                [0xf5a97f, 0xeed49f, 0xed8796, 0xf5bde6, 0xc6a0f6, 0x91d7e3],
            ),
            Self::Passionate => Palette::new(
                0xe78284,
                0xf2d5cf,
                0x45354b,
                0xef9f76,
                [0xeebebe, 0xea999c, 0xf4b8e4, 0xca9ee6, 0xe5c890, 0x99d1db],
            ),
            Self::FeverDream => Palette::new(
                0xcba6f7,
                0xf5e0dc,
                0x30213f,
                0x94e2d5,
                [0xf5c2e7, 0xcba6f7, 0x89dceb, 0x94e2d5, 0xfab387, 0xa6e3a1],
            ),
        }
    }

    pub fn next(self, direction: i32) -> Self {
        let index = Self::ALL.iter().position(|mood| *mood == self).unwrap_or(0) as i32;
        Self::ALL[(index + direction).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub sky: Rgb,
    pub paper: Rgb,
    pub ink: Rgb,
    pub accent: Rgb,
    pub grooves: [Rgb; 6],
}

impl Palette {
    const fn new(sky: u32, paper: u32, ink: u32, accent: u32, grooves: [u32; 6]) -> Self {
        Self {
            sky: rgb(sky),
            paper: rgb(paper),
            ink: rgb(ink),
            accent: rgb(accent),
            grooves: [
                rgb(grooves[0]),
                rgb(grooves[1]),
                rgb(grooves[2]),
                rgb(grooves[3]),
                rgb(grooves[4]),
                rgb(grooves[5]),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

const fn rgb(value: u32) -> Rgb {
    Rgb(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::Mood;

    #[test]
    fn mood_navigation_wraps() {
        assert_eq!(Mood::Calm.next(-1), Mood::FeverDream);
        assert_eq!(Mood::FeverDream.next(1), Mood::Calm);
    }

    #[test]
    fn every_mood_has_jamendo_tags() {
        for mood in Mood::ALL {
            assert!(!mood.search_tags().is_empty());
        }
    }
}
