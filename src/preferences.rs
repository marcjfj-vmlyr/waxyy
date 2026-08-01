use std::{fs, path::PathBuf};

use crate::mood::Mood;
use crate::storage::write_atomically;

const DEFAULT_VOLUME: f32 = 0.75;

/// Listener preferences are independent from discovery history, so a reset of
/// one never discards the other.
pub struct Preferences {
    path: Option<PathBuf>,
    mood: Mood,
    volume: f32,
}

impl Preferences {
    pub fn load() -> Self {
        let path = state_path();
        let contents = path.as_ref().and_then(|path| fs::read_to_string(path).ok());
        Self::from_contents(path, contents.as_deref())
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn save(&self, mood: Mood, volume: f32) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Preferences directory: {error}"))?;
        }
        write_atomically(
            path,
            &format!(
                "mood={}\nvolume={:.3}\n",
                mood.index(),
                volume.clamp(0.0, 1.0)
            ),
        )
        .map_err(|error| format!("Preferences: {error}"))
    }

    fn from_contents(path: Option<PathBuf>, contents: Option<&str>) -> Self {
        let mut mood = Mood::Calm;
        let mut volume = DEFAULT_VOLUME;
        for line in contents.unwrap_or_default().lines() {
            if let Some(value) = line.strip_prefix("mood=") {
                mood = value
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| Mood::ALL.get(index).copied())
                    .unwrap_or(mood);
            }
            if let Some(value) = line.strip_prefix("volume=") {
                volume = value
                    .parse::<f32>()
                    .ok()
                    .filter(|volume| volume.is_finite())
                    .map(|volume| volume.clamp(0.0, 1.0))
                    .unwrap_or(volume);
            }
        }
        Self { path, mood, volume }
    }
}

fn state_path() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .map(|state| state.join("waxyy/preferences"))
}

#[cfg(test)]
mod tests {
    use super::Preferences;
    use crate::mood::Mood;

    #[test]
    fn valid_preferences_restore_mood_and_volume() {
        let preferences = Preferences::from_contents(None, Some("mood=3\nvolume=0.42\n"));
        assert_eq!(preferences.mood(), Mood::Passionate);
        assert_eq!(preferences.volume(), 0.42);
    }

    #[test]
    fn malformed_preferences_fall_back_to_safe_defaults() {
        let preferences = Preferences::from_contents(None, Some("mood=99\nvolume=nan\n"));
        assert_eq!(preferences.mood(), Mood::Calm);
        assert_eq!(preferences.volume(), 0.75);
    }
}
