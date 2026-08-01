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
            Self::Calm => "ambient",
            Self::Focused => "instrumental",
            Self::Energetic => "dance",
            Self::Passionate => "pop",
            Self::FeverDream => "techno",
        }
    }

    pub const fn palette(self) -> Palette {
        match self {
            Self::Calm => Palette::new(
                0x74c7ec,
                0xcdd6f4,
                0x313244,
                0xfab387,
                [0x43c6c8, 0x67e8d5, 0x60a5fa, 0x818cf8, 0xa78bfa, 0x5eead4],
            ),
            Self::Focused => Palette::new(
                0x8bd5ca,
                0xcad3f5,
                0x363a4f,
                0xeed49f,
                [0x84cc16, 0x22c55e, 0x14b8a6, 0x0ea5e9, 0xfacc15, 0xa3e635],
            ),
            Self::Energetic => Palette::new(
                0xf5a97f,
                0xf4dbd6,
                0x3d3358,
                0xed8796,
                [0xfacc15, 0xf59e0b, 0xf97316, 0xef4444, 0xec4899, 0xa855f7],
            ),
            Self::Passionate => Palette::new(
                0xe78284,
                0xf2d5cf,
                0x45354b,
                0xef9f76,
                [0x9f1239, 0xbe123c, 0xe11d48, 0xf43f5e, 0xfb7185, 0xc026d3],
            ),
            Self::FeverDream => Palette::new(
                0xcba6f7,
                0xf5e0dc,
                0x30213f,
                0x94e2d5,
                [0x39ff14, 0x00f5ff, 0x0077ff, 0x8b5cff, 0xff00d4, 0xfff500],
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
        let mut queries = std::collections::HashSet::new();
        for mood in Mood::ALL {
            assert!(!mood.search_tags().is_empty());
            assert!(
                queries.insert(mood.search_tags()),
                "{} shares its catalog query with another mood",
                mood.name()
            );
        }
    }

    #[test]
    fn reported_regression_waveform_palettes_are_visibly_distinct() {
        let centers = Mood::ALL.map(|mood| {
            let grooves = mood.palette().grooves;
            grooves.iter().fold([0_i32; 3], |mut total, color| {
                total[0] += i32::from(color.0);
                total[1] += i32::from(color.1);
                total[2] += i32::from(color.2);
                total
            })
        });
        for left in 0..centers.len() {
            for right in left + 1..centers.len() {
                let distance = centers[left]
                    .iter()
                    .zip(centers[right])
                    .map(|(left, right)| (left - right).abs())
                    .sum::<i32>()
                    / 6;
                assert!(
                    distance >= 70,
                    "{} and {} waveform palettes differ by only {distance}",
                    Mood::ALL[left].name(),
                    Mood::ALL[right].name()
                );
            }
        }
    }
}
