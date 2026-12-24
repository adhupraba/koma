//! Recognised local artwork filename matching (design doc §8.4). Arbitrary images are never treated as artwork.

/// Role of a recognised local artwork file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalArtworkRole {
    /// Vertical poster (`poster.*`, `folder.*`, `<video>-poster.*`).
    Poster,
    /// Horizontal backdrop (`fanart.*`, `backdrop.*`, `<video>-fanart.*`).
    Backdrop,
    /// Transparent logo (`logo.*`, `clearlogo.*`).
    ClearLogo,
    /// Transparent character/title art (`clearart.*`).
    ClearArt,
    /// Video thumbnail (`<video>-thumb.*`).
    Thumb,
    /// Season poster (`seasonXX-poster.*`, or `season-specials-poster.*` as `0`).
    SeasonPoster(u16),
}

/// Classifies a single filename against Koma's recognised artwork names (design doc §8.4).
///
/// Matches using ASCII case-folding and rejects paths containing separators, unsupported extensions, and arbitrary
/// image names.
#[must_use]
pub fn classify_local_artwork(
    filename: &str,
    video_stem: Option<&str>,
) -> Option<LocalArtworkRole> {
    if filename.contains(['/', '\\']) {
        return None;
    }
    let (stem, ext) = filename.rsplit_once('.')?;
    if !is_supported_ext(ext) || stem.is_empty() {
        return None;
    }
    let lower = stem.to_ascii_lowercase();
    match lower.as_str() {
        "poster" | "folder" => return Some(LocalArtworkRole::Poster),
        "fanart" | "backdrop" => return Some(LocalArtworkRole::Backdrop),
        "logo" | "clearlogo" => return Some(LocalArtworkRole::ClearLogo),
        "clearart" => return Some(LocalArtworkRole::ClearArt),
        "season-specials-poster" => return Some(LocalArtworkRole::SeasonPoster(0)),
        _ => {}
    }
    if let Some(rest) = lower
        .strip_prefix("season")
        .and_then(|s| s.strip_suffix("-poster"))
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
        && let Ok(season) = rest.parse::<u16>()
    {
        return Some(LocalArtworkRole::SeasonPoster(season));
    }
    let video = video_stem?.trim().to_ascii_lowercase();
    if video.is_empty() {
        return None;
    }
    if let Some(suffix) = lower.strip_prefix(&video) {
        return match suffix {
            "-poster" => Some(LocalArtworkRole::Poster),
            "-fanart" => Some(LocalArtworkRole::Backdrop),
            "-thumb" => Some(LocalArtworkRole::Thumb),
            _ => None,
        };
    }
    None
}

/// Filters directory entry names to recognised artwork files, sorted by filename.
#[must_use]
pub fn find_local_artwork(
    entries: &[&str],
    video_stem: Option<&str>,
) -> Vec<(String, LocalArtworkRole)> {
    let mut matches: Vec<(String, LocalArtworkRole)> = entries
        .iter()
        .filter_map(|name| {
            classify_local_artwork(name, video_stem).map(|role| ((*name).to_owned(), role))
        })
        .collect();
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    matches
}

fn is_supported_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_folder_season_and_video_artwork_only() {
        assert_eq!(
            classify_local_artwork("Poster.JPG", None),
            Some(LocalArtworkRole::Poster)
        );
        assert_eq!(
            classify_local_artwork("folder.jpeg", None),
            Some(LocalArtworkRole::Poster)
        );
        assert_eq!(
            classify_local_artwork("fanart.png", None),
            Some(LocalArtworkRole::Backdrop)
        );
        assert_eq!(
            classify_local_artwork("backdrop.webp", None),
            Some(LocalArtworkRole::Backdrop)
        );
        assert_eq!(
            classify_local_artwork("logo.png", None),
            Some(LocalArtworkRole::ClearLogo)
        );
        assert_eq!(
            classify_local_artwork("clearlogo.png", None),
            Some(LocalArtworkRole::ClearLogo)
        );
        assert_eq!(
            classify_local_artwork("clearart.png", None),
            Some(LocalArtworkRole::ClearArt)
        );
        assert_eq!(
            classify_local_artwork("season-specials-poster.jpg", None),
            Some(LocalArtworkRole::SeasonPoster(0))
        );
        assert_eq!(
            classify_local_artwork("season02-poster.jpg", None),
            Some(LocalArtworkRole::SeasonPoster(2))
        );
        assert_eq!(
            classify_local_artwork("Glass.Harbour-poster.jpg", Some("Glass.Harbour")),
            Some(LocalArtworkRole::Poster)
        );
        assert_eq!(
            classify_local_artwork("glass.harbour-fanart.png", Some("Glass.Harbour")),
            Some(LocalArtworkRole::Backdrop)
        );
        assert_eq!(
            classify_local_artwork("Glass.Harbour-thumb.webp", Some("Glass.Harbour")),
            Some(LocalArtworkRole::Thumb)
        );

        for rejected in [
            "IMG_0001.jpg",
            "screenshot.png",
            "poster.gif",
            "poster.svg",
            ".jpg",
            "noext",
            "sub/poster.jpg",
            "sub\\poster.jpg",
            "season-poster.jpg",
            "seasonAB-poster.jpg",
            "season999999-poster.jpg",
            "Glass.Harbour-other.jpg",
            "Other-poster.jpg",
        ] {
            assert_eq!(
                classify_local_artwork(rejected, Some("Glass.Harbour")),
                None,
                "{rejected:?}"
            );
        }
        assert_eq!(classify_local_artwork("Film-poster.jpg", Some("   ")), None);
        assert_eq!(classify_local_artwork("Film-poster.jpg", None), None);
    }

    #[test]
    fn find_local_artwork_filters_and_sorts() {
        let found = find_local_artwork(
            &[
                "poster.jpg",
                "vacation.jpg",
                "fanart.png",
                "Film-thumb.webp",
            ],
            Some("Film"),
        );
        assert_eq!(
            found,
            vec![
                ("Film-thumb.webp".to_owned(), LocalArtworkRole::Thumb),
                ("fanart.png".to_owned(), LocalArtworkRole::Backdrop),
                ("poster.jpg".to_owned(), LocalArtworkRole::Poster),
            ]
        );
    }
}
