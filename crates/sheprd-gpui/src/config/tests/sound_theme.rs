use super::*;
use crate::config::preferences::Preference;

#[test]
fn sound_preferences_preserve_volume_and_round_trip_every_theme() -> anyhow::Result<()> {
    let temp = TempDirectory::new()?;
    let path = temp.0.join("local.toml");
    let original = "[sound]\nvolume = 62 # keep\n";
    fs::write(&path, original)?;
    let initial = Config::parse(original)?.sound;
    assert_eq!(initial.theme, SoundTheme::Classic);
    assert_eq!(initial.cue_volume(), 62);

    Config::save_preference_path(Preference::SoundEnabled(false), &path)?;
    for &theme in SoundTheme::ALL {
        Config::save_preference_path(Preference::SoundTheme(theme), &path)?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("volume = 62 # keep"));
        let sound = Config::parse(&text)?.sound;
        assert_eq!(sound.theme, theme);
        assert_eq!(sound.volume, 62);
        assert_eq!(sound.cue_volume(), 0);
    }
    Ok(())
}

#[test]
fn a_finished_sound_is_soft_until_saved_otherwise() -> anyhow::Result<()> {
    let temp = TempDirectory::new()?;
    let path = temp.0.join("local.toml");
    fs::write(&path, "[sound]\nvolume = 62 # keep\n")?;
    assert_eq!(
        Config::parse(&fs::read_to_string(&path)?)?.sound.finished,
        FinishedSound::Soft
    );
    for finished in [FinishedSound::Off, FinishedSound::Full, FinishedSound::Soft] {
        Config::save_preference_path(Preference::SoundFinished(finished), &path)?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("volume = 62 # keep"));
        assert_eq!(Config::parse(&text)?.sound.finished, finished);
    }
    assert!(Config::parse("[sound]\nfinished = 'loud'\n").is_err());
    Ok(())
}
