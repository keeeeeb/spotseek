//! What a run downloads: one link, or a list of them (Spotify and SoundCloud, mixed). The links
//! of a list are read at the same time and become one track list, in the order they were pasted.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use tokio::sync::Semaphore;

use crate::events::{Emitter, Event};
use crate::soundcloud;
use crate::spotify::{self, Collection};
use crate::youtube::YtDlp;

/// Links read at the same time. A SoundCloud link is a yt-dlp process, so fewer of those.
const SPOTIFY_AT_ONCE: usize = 6;
const SOUNDCLOUD_AT_ONCE: usize = 4;

/// The links in `input` (white space between them), each once.
pub fn split(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    input.split_whitespace().filter(|l| seen.insert(*l)).map(str::to_string).collect()
}

async fn read_one(ytdlp: &str, link: &str, limit: usize) -> Result<Collection> {
    if soundcloud::is_link(link) {
        soundcloud::extract(&YtDlp { bin: ytdlp.to_string() }, link, limit).await.map_err(|e| anyhow!("soundcloud: {e}"))
    } else {
        spotify::extract(link).await.map_err(|e| anyhow!("spotify: {e}"))
    }
}

/// Reads every link of `input`. In a list, a link that cannot be read is left out, with a note.
pub async fn read(ytdlp: &str, input: &str, limit: usize, emit: &Emitter) -> Result<Collection> {
    let links = split(input);
    let sc = !links.is_empty() && links.iter().all(|l| soundcloud::is_link(l));
    emit.emit(Event::phase(if sc { "soundcloud" } else { "spotify" }));
    if links.len() < 2 {
        emit.emit(Event::log(if sc { "Reading SoundCloud metadata..." } else { "Reading Spotify metadata..." }));
        return read_one(ytdlp, input.trim(), limit).await;
    }
    emit.emit(Event::log(format!("Reading {} links...", links.len())));
    let (spotify_sem, sc_sem) = (Arc::new(Semaphore::new(SPOTIFY_AT_ONCE)), Arc::new(Semaphore::new(SOUNDCLOUD_AT_ONCE)));
    let mut set = tokio::task::JoinSet::new();
    for (i, link) in links.iter().cloned().enumerate() {
        let sem = if soundcloud::is_link(&link) { sc_sem.clone() } else { spotify_sem.clone() };
        let ytdlp = ytdlp.to_string();
        set.spawn(async move {
            let _p = sem.acquire().await;
            (i, read_one(&ytdlp, &link, limit).await)
        });
    }
    let mut read: Vec<Option<Result<Collection>>> = links.iter().map(|_| None).collect();
    while let Some(r) = set.join_next().await {
        if let Ok((i, c)) = r {
            read[i] = Some(c);
        }
    }
    let mut colls = Vec::new();
    let mut first_error = None;
    for (link, r) in links.iter().zip(read) {
        let e = match r {
            Some(Ok(c)) if !c.tracks.is_empty() => {
                colls.push(c);
                continue;
            }
            Some(Ok(_)) => anyhow!("no tracks found"),
            Some(Err(e)) => e,
            None => anyhow!("reading it broke off"),
        };
        emit.emit(Event { code: "link_failed".into(), level: "warn".into(), message: link.clone(), line: format!("{link}: {e}"), ..Event::new("note") });
        first_error.get_or_insert(e);
    }
    if colls.is_empty() {
        return Err(anyhow!("none of the {} links could be read: {}", links.len(), first_error.unwrap_or_else(|| anyhow!("no tracks found"))));
    }
    Ok(join(colls))
}

/// One track list out of several. A track that is in more than one link stays once.
fn join(mut colls: Vec<Collection>) -> Collection {
    if colls.len() == 1 {
        return colls.remove(0);
    }
    let mut seen = HashSet::new();
    let name = format!("{} + {}", colls[0].name, colls.len() - 1);
    let cover = colls.iter().map(|c| c.cover.clone()).find(|c| !c.is_empty()).unwrap_or_default();
    let tracks = colls.into_iter().flat_map(|c| c.tracks).filter(|t| t.id.is_empty() || seen.insert(t.id.clone())).collect();
    Collection { kind: "links".into(), name, artist: String::new(), cover, tracks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spotify::Track;

    fn coll(kind: &str, name: &str, ids: &[&str]) -> Collection {
        let tracks = ids.iter().map(|id| Track { id: id.to_string(), title: format!("t{id}"), ..Default::default() }).collect();
        Collection { kind: kind.into(), name: name.into(), tracks, ..Default::default() }
    }

    #[test]
    fn splits_a_list_and_drops_repeats() {
        assert_eq!(split("a\nb  a\r\n c "), ["a", "b", "c"]);
        assert!(split(" \n").is_empty());
    }

    #[test]
    fn joins_in_order_and_keeps_each_track_once() {
        let c = join(vec![coll("track", "One", &["1"]), coll("album", "Al", &["2", "1", "3"]), coll("track", "Local", &[""]), coll("track", "Local 2", &[""])]);
        assert_eq!((c.kind.as_str(), c.name.as_str()), ("links", "One + 3"));
        assert_eq!(c.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "", ""]);
        // The only link that could be read keeps its own name and kind.
        assert_eq!(join(vec![coll("album", "Al", &["2"])]).kind, "album");
    }

    /// A stand-in for yt-dlp that answers after a while: later links first, and one fails.
    #[cfg(unix)]
    #[tokio::test]
    async fn reads_a_list_in_its_order_and_skips_what_fails() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("spotseek-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("yt-dlp");
        let script = r#"#!/bin/sh
for u in "$@"; do :; done
case "$u" in
  */bad) echo "ERROR: 404" >&2; exit 1;;
  */one) sleep 0.3;;
esac
n=${u##*/}
printf '{"id":"%s","title":"%s","uploader":"U","duration":100,"webpage_url":"%s"}\n' "$n" "$n" "$u"
"#;
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = seen.clone();
        let emit = Emitter::new(move |e| s.lock().unwrap().push((e.ev.to_string(), e.code.clone(), e.message.clone())));
        let bin = bin.to_string_lossy().into_owned();
        let c = read(&bin, "https://soundcloud.com/u/one https://soundcloud.com/u/bad\nhttps://soundcloud.com/u/two", 0, &emit).await.unwrap();
        assert_eq!(c.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!(c.name, "one + 1");
        let notes: Vec<_> = seen.lock().unwrap().iter().filter(|e| e.1 == "link_failed").cloned().collect();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].2, "https://soundcloud.com/u/bad");
        let e = read(&bin, "https://soundcloud.com/u/bad https://soundcloud.com/v/bad", 0, &emit).await.unwrap_err();
        assert!(e.to_string().contains("none of the 2 links"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
