//! Automatic Picture in Picture: a video playing in a tab you leave goes on playing in its own
//! window, as in Arc (Settings ▸ Tabs, and per site in the site menu; Cra's
//! AutoPictureInPictureMoment and its WebKit page script).

/// Whether leaving a page from the space `from` for one in `to` opens it. Arc opens it when you
/// switch to another tab, not when you switch spaces (the page stays in its space, as it does
/// when you go to another app), unless "Also when you switch spaces" is on. Without a space
/// before (the window's first pages) it is an ordinary switch.
pub fn opens_on_leaving<T: PartialEq>(from: Option<T>, to: Option<T>, also_on_space_switch: bool) -> bool {
    match (from, to) {
        (Some(f), Some(t)) => f == t || also_on_space_switch,
        _ => true,
    }
}

/// The page's playing video, the largest if there are several, asked into Picture in Picture.
/// A video that says `disablePictureInPicture`, or one already there, is left alone. Answers
/// "asked" or "none".
pub const SCRIPT: &str = r#"(() => {
  if (document.pictureInPictureElement) return 'none';
  const area = v => { const r = v.getBoundingClientRect(); return r.width * r.height; };
  const v = [...document.querySelectorAll('video')]
    .filter(v => !v.paused && !v.ended && v.readyState >= 2 && !v.disablePictureInPicture)
    .sort((a, b) => area(b) - area(a))[0];
  if (!v) return 'none';
  v.requestPictureInPicture().catch(() => {});
  return 'asked';
})()"#;

/// A page shown again: its video comes home from Picture in Picture.
pub const HOME_SCRIPT: &str = "(() => { if (document.pictureInPictureElement) document.exitPictureInPicture().catch(() => {}); return ''; })()";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_switch_opens_it_and_a_space_switch_only_when_asked() {
        assert!(opens_on_leaving(Some(1), Some(1), false));
        assert!(!opens_on_leaving(Some(1), Some(2), false));
        assert!(opens_on_leaving(Some(1), Some(2), true));
        assert!(opens_on_leaving(None, Some(2), false));
    }
}
