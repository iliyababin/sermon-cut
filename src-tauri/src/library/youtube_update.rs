//! "Update on YouTube": give a video already on YouTube the review's
//! current thumbnail, title and description, without uploading it again.
//! Only what differs from what the upload record says YouTube has is sent
//! (`thumbnails.set`, `videos.update`), and each step that works is
//! recorded on its own, so a partial failure leaves an accurate record.

use super::*;
use crate::upload::{post, Endpoints, Thumbnail, TokenSource, UploadError};

/// What the review asks YouTube to have. The thumbnail is resolved exactly
/// as for an upload (`resolve_thumbnail`: the source's render when its key
/// is `render_key`, else the plain source).
#[derive(Debug, Clone)]
pub struct YouTubeUpdateRequest {
    pub youtube_id: String,
    pub title: String,
    pub description: String,
    pub thumbnail_source: Option<String>,
    pub render_key: Option<String>,
}

/// What an update did. `error` says what didn't work when something else
/// did (when nothing did, the update fails instead).
#[derive(Debug, Clone, Serialize)]
pub struct YouTubeUpdate {
    pub thumbnail_updated: bool,
    pub metadata_updated: bool,
    pub error: Option<String>,
    /// The upload's record as it is now.
    pub upload: Option<UploadRecord>,
}

/// What to send, decided against the record.
pub struct PreparedUpdate<'a> {
    pub youtube_id: String,
    pub thumbnail: Option<(Thumbnail, SentThumbnail)>,
    pub metadata: Option<(String, String)>,
    busy: BusyGuard<'a>,
}

impl Library {
    /// Mark the video busy (so no upload or processing can run meanwhile)
    /// and work out what differs from what YouTube has. Refused for a
    /// YouTube id that isn't one of the video's uploads. Files are read on
    /// a blocking thread. Finish with `finish_youtube_update`.
    pub async fn begin_youtube_update(&self, id: &str, req: &YouTubeUpdateRequest) -> Result<PreparedUpdate<'_>, String> {
        let (busy, paths, entry, data) = self.begin_op(id).await?;
        let on = entry
            .uploads
            .iter()
            .rev()
            .find(|u| u.video_id.as_deref() == Some(req.youtube_id.as_str()))
            .map(|u| u.on_youtube.clone())
            .ok_or("That YouTube video isn't one of this video's uploads.")?;
        let video = id.to_string();
        let (source, key) = (req.thumbnail_source.clone(), req.render_key.clone());
        let known = on.thumbnail.clone();
        let thumbnail = blocking(move || -> Result<Option<(Thumbnail, SentThumbnail)>, String> {
            let dir = paths.video_dir(&video)?;
            match resolve_thumbnail(&dir, &data, source.as_deref(), key.as_deref())? {
                Some((path, sent)) if known.as_ref() != Some(&sent) => {
                    let thumbnail = Thumbnail::read(&path).map_err(|e| format!("Couldn't read the thumbnail: {}", e.user_message()))?;
                    Ok(Some((thumbnail, sent)))
                }
                _ => Ok(None),
            }
        })
        .await??;
        let same = on.title.as_deref() == Some(req.title.as_str()) && on.description.as_deref() == Some(req.description.as_str());
        let metadata = (!same).then(|| (req.title.clone(), req.description.clone()));
        Ok(PreparedUpdate { youtube_id: req.youtube_id.clone(), thumbnail, metadata, busy })
    }

    /// Record what was set (`thumbnail`, `metadata`: the steps that worked)
    /// on the upload, then free the video. A thumbnail that was set clears
    /// the upload's thumbnail warning. Returns the record.
    pub fn finish_youtube_update(
        &self,
        id: &str,
        prepared: PreparedUpdate<'_>,
        thumbnail: Option<SentThumbnail>,
        metadata: Option<(String, String)>,
    ) -> Option<UploadRecord> {
        let PreparedUpdate { youtube_id, busy, .. } = prepared;
        let changed = thumbnail.is_some() || metadata.is_some();
        let mut g = self.inner();
        let record = g.entry_mut(id).ok().and_then(|e| {
            let rec = e.uploads.iter_mut().rev().find(|u| u.video_id.as_deref() == Some(youtube_id.as_str()))?;
            if let Some(sent) = thumbnail {
                rec.on_youtube.thumbnail = Some(sent);
                rec.warnings.retain(|w| w.kind != WarningKind::Thumbnail);
            }
            if let Some((title, description)) = metadata {
                rec.on_youtube.title = Some(title);
                rec.on_youtube.description = Some(description);
            }
            Some(rec.clone())
        });
        if changed && record.is_some() {
            g.save_logged();
        }
        // Recorded first, then free: the next update sees this one.
        drop(g);
        drop(busy);
        record
    }
}

/// "Update on YouTube" for one of the video's uploads: send the thumbnail
/// and/or the title and description that differ from what YouTube has,
/// each with a fresh token refreshed once after a 401. The video is busy
/// meanwhile. Fails, with nothing recorded, when nothing could be set.
pub async fn update_on_youtube(
    lib: &Library,
    http: &reqwest::Client,
    endpoints: &Endpoints,
    tokens: &dyn TokenSource,
    id: &str,
    req: &YouTubeUpdateRequest,
) -> Result<YouTubeUpdate, String> {
    if req.title.trim().is_empty() {
        return Err("Add a title before updating the video on YouTube.".into());
    }
    let prepared = lib.begin_youtube_update(id, req).await?;
    let youtube_id = prepared.youtube_id.clone();
    log::info!(
        "Updating {} on YouTube:{}{}",
        youtube_id,
        if prepared.thumbnail.is_some() { " thumbnail" } else { "" },
        if prepared.metadata.is_some() { " title and description" } else { "" }
    );

    let mut errors: Vec<(&str, UploadError)> = Vec::new();
    let mut thumbnail_set = None;
    if let Some((thumbnail, sent)) = &prepared.thumbnail {
        match post::set_thumbnail_authed(http, endpoints, tokens, &youtube_id, thumbnail).await {
            Ok(()) => thumbnail_set = Some(sent.clone()),
            Err(e) => errors.push(("The thumbnail wasn't updated.", e)),
        }
    }
    let mut metadata_set = None;
    if let Some((title, description)) = &prepared.metadata {
        match post::update_metadata_authed(http, endpoints, tokens, &youtube_id, title, description).await {
            Ok(()) => metadata_set = Some((title.clone(), description.clone())),
            Err(e) => errors.push(("The title and description weren't updated.", e)),
        }
    }

    let (thumbnail_updated, metadata_updated) = (thumbnail_set.is_some(), metadata_set.is_some());
    let upload = lib.finish_youtube_update(id, prepared, thumbnail_set, metadata_set);
    let messages: Vec<String> = errors.iter().map(|(_, e)| e.user_message()).collect();
    let error = match errors.as_slice() {
        [] => None,
        // Both steps failed the same way (e.g. signed out): say it once.
        [_, _] if messages[0] == messages[1] => Some(messages[0].clone()),
        _ => Some(errors.iter().map(|(what, e)| format!("{} {}", what, e.user_message())).collect::<Vec<_>>().join(" ")),
    };
    match error {
        Some(error) if !thumbnail_updated && !metadata_updated => Err(error),
        error => Ok(YouTubeUpdate { thumbnail_updated, metadata_updated, error, upload }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{outcome, processed_library, public, rendered, png};
    use super::*;
    use crate::upload::test_server::MockServer;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// tok1, then tok2 after a refresh.
    struct Tokens {
        current: std::sync::Mutex<String>,
        refreshes: AtomicU32,
    }
    impl Tokens {
        fn new() -> Self {
            Tokens { current: std::sync::Mutex::new("tok1".into()), refreshes: AtomicU32::new(0) }
        }
    }
    impl TokenSource for Tokens {
        fn token(&self) -> futures::future::BoxFuture<'_, Result<String, UploadError>> {
            Box::pin(async { Ok(self.current.lock().unwrap().clone()) })
        }
        fn refresh(&self) -> futures::future::BoxFuture<'_, Result<String, UploadError>> {
            Box::pin(async {
                self.refreshes.fetch_add(1, Ordering::SeqCst);
                *self.current.lock().unwrap() = "tok2".into();
                Ok("tok2".to_string())
            })
        }
    }

    struct Setup {
        _t: tempfile::TempDir,
        lib: Arc<Library>,
        id: String,
        server: MockServer,
        tokens: Tokens,
    }

    /// A video uploaded as "vid1" with title "T", description "D" and the
    /// selected option (thumbnail_option_2.jpg, no render) as thumbnail.
    async fn uploaded() -> Setup {
        let (_t, lib, id, _dir) = processed_library();
        let mut job = lib.begin_upload(&id, None, None).await.unwrap();
        job.metadata = Some(("T".into(), "D".into()));
        lib.finish_upload(&id, job, Some(&outcome("vid1", vec![])), &public());
        Setup { _t, lib, id, server: MockServer::start().await, tokens: Tokens::new() }
    }

    fn request(title: &str, description: &str, source: &str, key: Option<&str>) -> YouTubeUpdateRequest {
        YouTubeUpdateRequest {
            youtube_id: "vid1".into(),
            title: title.into(),
            description: description.into(),
            thumbnail_source: Some(source.into()),
            render_key: key.map(String::from),
        }
    }

    impl Setup {
        async fn update(&self, req: &YouTubeUpdateRequest) -> Result<YouTubeUpdate, String> {
            let endpoints = Endpoints::at(&self.server.base);
            update_on_youtube(&self.lib, &crate::upload::build_client(), &endpoints, &self.tokens, &self.id, req).await
        }
        fn record(&self) -> UploadRecord {
            self.lib.detail(&self.id).unwrap().video.uploads.last().unwrap().clone()
        }
        fn sent(&self) -> (u32, usize) {
            self.server.with(|s| (s.thumbnails, s.video_updates.len()))
        }
    }

    fn thumb(source: &str, key: Option<&str>) -> Option<SentThumbnail> {
        Some(SentThumbnail { source: source.into(), render_key: key.map(String::from) })
    }

    #[tokio::test]
    async fn an_upload_records_what_youtube_has() {
        let s = uploaded().await;
        let on = s.record().on_youtube;
        assert_eq!((on.title.as_deref(), on.description.as_deref()), (Some("T"), Some("D")));
        assert_eq!(on.thumbnail, thumb("thumbnail_option_2.jpg", None));
        // Unchanged: nothing is sent.
        let r = s.update(&request("T", "D", "thumbnail_option_2.jpg", None)).await.unwrap();
        assert!(!r.thumbnail_updated && !r.metadata_updated && r.error.is_none());
        assert_eq!(s.sent(), (0, 0));
    }

    #[tokio::test]
    async fn thumbnail_only() {
        let s = uploaded().await;
        let r = s.update(&request("T", "D", "thumbnail_option_1.jpg", None)).await.unwrap();
        assert!(r.thumbnail_updated && !r.metadata_updated && r.error.is_none());
        assert_eq!(s.sent(), (1, 0));
        assert_eq!(s.record().on_youtube.thumbnail, thumb("thumbnail_option_1.jpg", None));
        assert_eq!(r.upload.unwrap().on_youtube, s.record().on_youtube);
    }

    #[tokio::test]
    async fn the_render_is_sent_and_recorded_with_its_key() {
        let s = uploaded().await;
        rendered(&s.lib, &s.id, "thumbnail_option_2.jpg", "T", png()).await.unwrap();
        let key = s.lib.detail(&s.id).unwrap().renders[0].render_key.clone();
        let r = s.update(&request("T", "D", "thumbnail_option_2.jpg", Some(&key))).await.unwrap();
        assert!(r.thumbnail_updated);
        assert_eq!(s.record().on_youtube.thumbnail, thumb("thumbnail_option_2.jpg", Some(&key)));
        // A key that doesn't match sends the plain image, as an upload does.
        let r = s.update(&request("T", "D", "thumbnail_option_2.jpg", Some("old"))).await.unwrap();
        assert!(r.thumbnail_updated);
        assert_eq!(s.record().on_youtube.thumbnail, thumb("thumbnail_option_2.jpg", None));
        assert_eq!(s.sent(), (2, 0));
    }

    #[tokio::test]
    async fn metadata_only() {
        let s = uploaded().await;
        let r = s.update(&request("New", "Words", "thumbnail_option_2.jpg", None)).await.unwrap();
        assert!(!r.thumbnail_updated && r.metadata_updated);
        assert_eq!(s.sent(), (0, 1));
        let body = s.server.with(|m| m.video_updates[0].clone());
        assert_eq!((body["id"].as_str(), body["snippet"]["title"].as_str()), (Some("vid1"), Some("New")));
        assert_eq!(body["snippet"]["description"], "Words");
        let on = s.record().on_youtube;
        assert_eq!((on.title.as_deref(), on.description.as_deref()), (Some("New"), Some("Words")));
    }

    #[tokio::test]
    async fn both() {
        let s = uploaded().await;
        let r = s.update(&request("New", "D", "thumbnail_option_1.jpg", None)).await.unwrap();
        assert!(r.thumbnail_updated && r.metadata_updated && r.error.is_none());
        assert_eq!(s.sent(), (1, 1));
        // Survives a restart.
        let reopened = Library::new(s.lib.root().unwrap().to_string_lossy().to_string());
        reopened.open_blocking(true);
        let on = reopened.detail(&s.id).unwrap().video.uploads[0].on_youtube.clone();
        assert_eq!(on.title.as_deref(), Some("New"));
        assert_eq!(on.thumbnail, thumb("thumbnail_option_1.jpg", None));
    }

    #[tokio::test]
    async fn an_expired_token_is_refreshed_once() {
        let s = uploaded().await;
        s.server.with(|m| m.token = "tok2".into());
        let r = s.update(&request("New", "D", "thumbnail_option_1.jpg", None)).await.unwrap();
        assert!(r.thumbnail_updated && r.metadata_updated);
        assert_eq!(s.tokens.refreshes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failure_keeps_the_record() {
        let s = uploaded().await;
        let before = s.record().on_youtube;
        s.server.with(|m| {
            m.thumbnail_status = 403;
            m.videos_status = 403;
        });
        let err = s.update(&request("New", "D", "thumbnail_option_1.jpg", None)).await.unwrap_err();
        assert!(err.contains("The thumbnail wasn't updated.") && err.contains("weren't updated"), "{err}");
        assert_eq!(s.record().on_youtube, before);
        // Free again afterwards.
        assert!(!s.lib.detail(&s.id).unwrap().video.busy);
        // Signed out: said once.
        s.server.with(|m| m.token = "other".into());
        let err = s.update(&request("New", "D", "thumbnail_option_1.jpg", None)).await.unwrap_err();
        assert!(!err.contains("wasn't updated"), "{err}");
        assert_eq!(s.record().on_youtube, before);
    }

    #[tokio::test]
    async fn a_partial_failure_records_what_worked() {
        let s = uploaded().await;
        let warning = UploadWarning { kind: WarningKind::Thumbnail, message: "t".into() };
        s.lib.inner().entry_mut(&s.id).unwrap().uploads[0].warnings = vec![warning];
        s.server.with(|m| m.videos_status = 500);
        let r = s.update(&request("New", "Words", "thumbnail_option_1.jpg", None)).await.unwrap();
        assert!(r.thumbnail_updated && !r.metadata_updated);
        assert!(r.error.as_deref().unwrap().starts_with("The title and description weren't updated."), "{:?}", r.error);
        let rec = s.record();
        assert_eq!(rec.on_youtube.thumbnail, thumb("thumbnail_option_1.jpg", None));
        assert_eq!((rec.on_youtube.title.as_deref(), rec.on_youtube.description.as_deref()), (Some("T"), Some("D")));
        assert!(rec.warnings.is_empty(), "the thumbnail is set now");

        // The other way round.
        s.server.with(|m| {
            m.videos_status = 200;
            m.thumbnail_status = 403;
        });
        let r = s.update(&request("New", "Words", "thumbnail_option_2.jpg", None)).await.unwrap();
        assert!(!r.thumbnail_updated && r.metadata_updated);
        assert!(r.error.as_deref().unwrap().starts_with("The thumbnail wasn't updated."));
        let on = s.record().on_youtube;
        assert_eq!(on.thumbnail, thumb("thumbnail_option_1.jpg", None));
        assert_eq!(on.title.as_deref(), Some("New"));
    }

    #[tokio::test]
    async fn only_the_videos_own_uploads() {
        let s = uploaded().await;
        let mut req = request("New", "D", "thumbnail_option_1.jpg", None);
        req.youtube_id = "someone-elses".into();
        let err = s.update(&req).await.unwrap_err();
        assert!(err.contains("isn't one of this video's uploads"), "{err}");
        assert_eq!(s.sent(), (0, 0));
        assert!(!s.lib.detail(&s.id).unwrap().video.busy);
        // Nor an option that isn't the video's.
        let err = s.update(&request("New", "D", "../x.jpg", None)).await.unwrap_err();
        assert!(err.contains("isn't one of this video's thumbnails"), "{err}");
        // Nor without a title.
        assert!(s.update(&request(" ", "D", "thumbnail_option_1.jpg", None)).await.is_err());
        assert_eq!(s.sent(), (0, 0));
    }

    #[tokio::test]
    async fn refused_while_the_video_is_busy_and_busy_meanwhile() {
        let s = uploaded().await;
        let job = s.lib.begin_upload(&s.id, None, None).await.unwrap();
        let err = s.update(&request("New", "D", "thumbnail_option_1.jpg", None)).await.unwrap_err();
        assert!(err.contains("busy"), "{err}");
        assert_eq!(s.sent(), (0, 0));
        s.lib.finish_upload(&s.id, job, None, &public());

        // While an update runs, an upload can't start.
        let req = request("New", "D", "thumbnail_option_1.jpg", None);
        let prepared = s.lib.begin_youtube_update(&s.id, &req).await.unwrap();
        assert!(s.lib.begin_upload(&s.id, None, None).await.is_err());
        assert!(s.lib.begin_youtube_update(&s.id, &req).await.is_err());
        s.lib.finish_youtube_update(&s.id, prepared, None, None);
        assert!(s.lib.begin_upload(&s.id, None, None).await.is_ok());
    }
}
