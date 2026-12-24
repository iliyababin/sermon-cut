//! The upload against the local mock server, one injected fault at a time.

use super::client::{EarlierUpload, Uploaded, Uploader, VideoUpload};
use super::session::MemoryStore;
use super::test_server::{Fault, MockServer, QueryFault};
use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

const CHUNK: u64 = 256 * 1024;

struct FakeTokens {
    current: Mutex<String>,
    next: String,
    refreshes: AtomicU32,
}

impl FakeTokens {
    fn new() -> Self {
        FakeTokens { current: Mutex::new("tok1".into()), next: "tok2".into(), refreshes: AtomicU32::new(0) }
    }
}

impl TokenSource for FakeTokens {
    fn token(&self) -> BoxFuture<'_, Result<String, UploadError>> {
        Box::pin(async move { Ok(self.current.lock().unwrap().clone()) })
    }
    fn refresh(&self) -> BoxFuture<'_, Result<String, UploadError>> {
        Box::pin(async move {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            *self.current.lock().unwrap() = self.next.clone();
            Ok(self.next.clone())
        })
    }
}

struct Harness {
    server: MockServer,
    cfg: UploadConfig,
    sleeps: Arc<Mutex<Vec<Duration>>>,
    http: reqwest::Client,
    tokens: FakeTokens,
    store: MemoryStore,
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    data: Vec<u8>,
}

impl Harness {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let recorded = sleeps.clone();
        let cfg = UploadConfig {
            endpoints: Endpoints::at(&server.base),
            chunk_size: CHUNK,
            stall_timeout: Duration::from_millis(300),
            backoff: Backoff {
                initial: Duration::from_millis(1),
                max: Duration::from_millis(5),
                max_retry_after: Duration::from_secs(600),
            },
            max_attempts: 4,
            sleep: Arc::new(move |d| {
                recorded.lock().unwrap().push(d);
                Box::pin(async {})
            }),
            cancel_check: Duration::from_millis(300),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trimmed.mp4");
        // Three full chunks and a short last one.
        let data: Vec<u8> = (0..(3 * CHUNK + 1000)).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        Harness {
            server,
            cfg,
            sleeps,
            http: build_client(),
            tokens: FakeTokens::new(),
            store: MemoryStore::default(),
            _dir: dir,
            path,
            data,
        }
    }

    fn faults(&self, faults: Vec<Fault>) {
        self.server.with(|s| s.faults = faults.into());
    }

    fn video(&self) -> VideoUpload<'_> {
        VideoUpload {
            path: &self.path,
            file_hash: "hash1",
            metadata: serde_json::json!({"snippet": {"title": "Sermon"}, "status": {"privacyStatus": "public"}}),
        }
    }

    async fn upload_full(&self, cancel: &CancellationToken) -> Result<Uploaded, UploadError> {
        let uploader = Uploader { http: &self.http, cfg: &self.cfg, tokens: &self.tokens, cancel };
        uploader.upload(&self.store, &self.video(), &|_, _| {}).await
    }

    async fn upload_with(&self, cancel: &CancellationToken) -> Result<String, UploadError> {
        self.upload_full(cancel).await.map(|u| {
            assert_eq!((u.earlier.as_ref(), u.before_cancel), (None, false), "a plain upload");
            u.video_id
        })
    }

    /// A stored session at `uri` for exactly this upload.
    fn matching_session(&self, uri: String) -> UploadSession {
        let mtime = std::fs::metadata(&self.path).unwrap().modified().unwrap();
        let mtime_ms = mtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let json = self.video().metadata.to_string();
        let mhash = session::metadata_hash(&json, "video/mp4", "trimmed.mp4", mtime_ms);
        let key = session::file_key("video/mp4", "trimmed.mp4", mtime_ms);
        UploadSession::new(uri, "hash1", self.data.len() as u64, &mhash).with_file_key(&key)
    }

    async fn upload(&self) -> Result<String, UploadError> {
        self.upload_with(&CancellationToken::new()).await
    }

    /// Session `id` holds the whole file.
    fn assert_complete_once_in(&self, id: &str) {
        assert_eq!(self.server.with(|s| s.sessions[id].data.clone()), self.data);
    }

    /// The whole file arrived once, with nothing sent twice.
    fn assert_complete_once(&self) {
        assert_eq!(self.server.stored(), self.data, "stored bytes differ");
        assert_eq!(self.server.with(|s| s.bytes_stored), self.data.len() as u64, "bytes were stored twice");
    }
}

#[tokio::test]
async fn uploads_in_chunks() {
    let h = Harness::new().await;
    let progress = Mutex::new(Vec::new());
    let uploader = Uploader { http: &h.http, cfg: &h.cfg, tokens: &h.tokens, cancel: &CancellationToken::new() };
    let id = uploader.upload(&h.store, &h.video(), &|sent, total| progress.lock().unwrap().push((sent, total))).await.unwrap().video_id;
    assert_eq!(id, "vid1");
    h.assert_complete_once();
    assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts, s.queries)), (1, 4, 0));
    assert_eq!(h.server.with(|s| s.content_types.clone()), vec!["video/mp4".to_string()]);
    assert!(h.store.load().is_none(), "the session is cleared on success");
    let progress = progress.into_inner().unwrap();
    assert_eq!(progress.last(), Some(&(h.data.len() as u64, h.data.len() as u64)));
}

#[tokio::test]
async fn retries_503_honouring_retry_after() {
    let h = Harness::new().await;
    h.faults(vec![Fault::Status { code: 503, retry_after: Some("7".into()) }]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.sleeps.lock().unwrap().as_slice(), &[Duration::from_secs(7)]);
    // Before resuming, the server was asked where to continue.
    assert_eq!(h.server.with(|s| s.queries), 1);
}

#[tokio::test]
async fn retries_429_with_backoff() {
    let h = Harness::new().await;
    h.faults(vec![Fault::Status { code: 429, retry_after: None }, Fault::Status { code: 500, retry_after: None }]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    let sleeps = h.sleeps.lock().unwrap().clone();
    assert_eq!(sleeps.len(), 2);
    assert!(sleeps.iter().all(|d| *d <= Duration::from_millis(5)));
}

#[tokio::test]
async fn dropped_connection_after_store_resumes_without_resending() {
    let h = Harness::new().await;
    h.faults(vec![Fault::DropAfterStore]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.server.with(|s| s.chunk_puts), 4);
}

#[tokio::test]
async fn completed_but_reply_lost_is_not_uploaded_twice() {
    let h = Harness::new().await;
    h.server.with(|s| {
        s.faults = vec![
            // Three chunks go through; the last one is stored but its reply lost.
            Fault::PartialStore(CHUNK as usize),
            Fault::PartialStore(CHUNK as usize),
            Fault::PartialStore(CHUNK as usize),
            Fault::DropAfterStore,
        ]
        .into()
    });
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    // The status query found it complete: no fifth PUT, no new session.
    assert_eq!(h.server.with(|s| (s.chunk_puts, s.queries, s.creates)), (4, 1, 1));
    assert!(h.store.load().is_none());
}

#[tokio::test]
async fn partial_308_resumes_from_range() {
    let mut h = Harness::new().await;
    h.cfg.chunk_size = 2 * CHUNK;
    // 1000 bytes past a block: only the whole block is kept.
    h.faults(vec![Fault::PartialStore(CHUNK as usize + 1000)]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    // One block, then the rest from there in two chunks.
    assert_eq!(h.server.with(|s| (s.chunk_puts, s.queries)), (3, 0));
    assert!(h.sleeps.lock().unwrap().is_empty(), "progress isn't a failure");
}

#[tokio::test]
async fn stalled_request_is_abandoned_and_resumed() {
    let h = Harness::new().await;
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::Stall]);
    let started = std::time::Instant::now();
    assert_eq!(h.upload().await.unwrap(), "vid1");
    assert!(started.elapsed() < Duration::from_secs(5));
    h.assert_complete_once();
    assert_eq!(h.sleeps.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn gives_up_after_repeated_stalls() {
    let h = Harness::new().await;
    h.faults(vec![Fault::Stall; 4]);
    assert_eq!(h.upload().await, Err(UploadError::Stalled));
    // The session is kept for next time.
    assert!(h.store.load().is_some());
}

#[tokio::test]
async fn token_expiring_mid_upload_is_refreshed() {
    let h = Harness::new().await;
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::ExpireToken("tok2".into())]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.tokens.refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn auth_failing_after_refresh_stops() {
    let h = Harness::new().await;
    // The server wants a token the refresh never produces.
    h.faults(vec![Fault::ExpireToken("other".into())]);
    let err = h.upload().await.unwrap_err();
    assert!(matches!(err, UploadError::Auth(_)), "{:?}", err);
    assert_eq!(err.user_message(), error::SIGN_IN_AGAIN);
    assert_eq!(h.tokens.refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn session_gone_starts_a_new_one() {
    for code in [404, 410] {
        let h = Harness::new().await;
        h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::Gone(code)]);
        assert_eq!(h.upload().await.unwrap(), "vid2");
        assert_eq!(h.server.stored(), h.data);
        assert_eq!(h.server.with(|s| s.creates), 2);
        assert!(h.store.load().is_none());
    }
}

#[tokio::test]
async fn a_second_attempt_continues_the_persisted_session() {
    let mut h = Harness::new().await;
    h.cfg.max_attempts = 2;
    let busy = || Fault::Status { code: 503, retry_after: None };
    h.faults(vec![Fault::PartialStore(CHUNK as usize), busy(), busy()]);
    let err = h.upload().await.unwrap_err();
    assert!(matches!(err, UploadError::Http { status: 503, .. }));
    let kept = h.store.load().expect("the session is kept after a failure");

    // Next attempt (a new app run, say): same session, from where it was.
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.server.with(|s| s.creates), 1);
    assert!(kept.uri.contains("/session/s1"));
}

#[tokio::test]
async fn changed_metadata_or_old_session_starts_fresh() {
    let h = Harness::new().await;
    h.store.save(Some(&UploadSession::new(format!("{}/session/nope", h.server.base), "hash1", h.data.len() as u64, "other")));
    assert_eq!(h.upload().await.unwrap(), "vid1");
    // Asked first; the 404 is a definite answer.
    assert_eq!(h.server.with(|s| (s.creates, s.queries)), (1, 1));

    let h = Harness::new().await;
    let mut old = UploadSession::new(format!("{}/session/nope", h.server.base), "hash1", h.data.len() as u64, "x");
    old.created = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339();
    h.store.save(Some(&old));
    assert_eq!(h.upload().await.unwrap(), "vid1");
    assert_eq!(h.server.with(|s| (s.creates, s.queries)), (1, 1));
}

#[tokio::test]
async fn failures_reset_when_a_chunk_makes_progress() {
    let mut h = Harness::new().await;
    h.cfg.max_attempts = 2;
    let busy = || Fault::Status { code: 503, retry_after: None };
    let ok = || Fault::PartialStore(CHUNK as usize);
    // One failure before every chunk: never two in a row without progress.
    h.faults(vec![busy(), ok(), busy(), ok(), busy(), ok(), busy()]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.sleeps.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn cancel_stops_and_keeps_the_session() {
    let mut h = Harness::new().await;
    h.cfg.stall_timeout = Duration::from_secs(30);
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::Stall]);
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let server = h.server.clone();
    tokio::spawn(async move {
        // The second chunk has been read and gets no answer.
        server.wait_until(|s| s.chunk_puts >= 2).await;
        c.cancel();
    });
    let started = std::time::Instant::now();
    assert_eq!(h.upload_with(&cancel).await, Err(UploadError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(h.store.load().is_some());

    // And the next attempt continues it.
    assert_eq!(h.upload().await.unwrap(), "vid1");
    assert_eq!(h.server.stored(), h.data);
    assert_eq!(h.server.with(|s| s.creates), 1);
}

#[tokio::test]
async fn post_upload_problems_become_warnings() {
    let h = Harness::new().await;
    h.server.with(|s| {
        s.thumbnail_status = 403;
        s.playlist_status = 404;
    });
    let thumb = h._dir.path().join("thumb.jpg");
    std::fs::write(&thumb, b"jpg").unwrap();
    let after = AfterUpload {
        thumbnail: Some(post::Thumbnail::read(&thumb).unwrap()),
        captions: Some("1\n00:00:00,000 --> 00:00:01,000\nhi\n".into()),
        playlist_id: Some("PL1".into()),
    };
    let outcome = run(&h.http, &h.cfg, &h.tokens, &h.store, &CancellationToken::new(), &h.video(), &after, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(outcome.video_id, "vid1");
    assert_eq!(outcome.url, "https://youtube.com/watch?v=vid1");
    let kinds: Vec<_> = outcome.warnings.iter().map(|w| w.kind).collect();
    assert_eq!(kinds, vec![WarningKind::Thumbnail, WarningKind::Playlist]);
    assert!(outcome.warnings[0].message.contains("can't set custom thumbnails"), "{}", outcome.warnings[0].message);
    assert_eq!(h.server.with(|s| (s.thumbnails, s.captions, s.playlist_adds)), (1, 1, 1));

    // Setting the thumbnail again, by the stored video id, works once allowed.
    h.server.with(|s| s.thumbnail_status = 200);
    post::set_thumbnail(&h.http, &h.cfg.endpoints, "tok1", &outcome.video_id, after.thumbnail.as_ref().unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn post_upload_steps_refresh_an_expired_token() {
    let h = Harness::new().await;
    let id = h.upload().await.unwrap();
    // The token expired while the video was uploading.
    h.server.with(|s| s.token = "tok2".into());
    let after = AfterUpload { captions: Some("1\n00:00:00,000 --> 00:00:01,000\nhi\n".into()), ..Default::default() };
    let warnings = post::after_upload(&h.http, &h.cfg.endpoints, &h.tokens, &id, &after).await;
    assert!(warnings.is_empty(), "{:?}", warnings);
    assert_eq!(h.tokens.refreshes.load(Ordering::SeqCst), 1);
}

// Settling a stored session (docs/INVARIANTS.md #8, #9): every answer.

#[tokio::test]
async fn a_finished_session_for_this_upload_completes_it() {
    let h = Harness::new().await;
    let uri = h.server.add_session(&h.data, h.data.len(), "vidA");
    h.store.save(Some(&h.matching_session(uri)));
    assert_eq!(h.upload().await.unwrap(), "vidA");
    assert_eq!(h.server.with(|s| (s.creates, s.queries, s.chunk_puts)), (1, 1, 0));
    assert!(h.store.load().is_none());
}

#[tokio::test]
async fn a_finished_session_with_other_metadata_is_offered_not_reuploaded() {
    let h = Harness::new().await;
    let uri = h.server.add_session(&h.data, h.data.len(), "vidA");
    let s = h.matching_session(uri);
    h.store.save(Some(&UploadSession { metadata_hash: "old title".into(), ..s }));
    let after = AfterUpload { captions: Some("1\n00:00:00,000 --> 00:00:01,000\nhi\n".into()), ..Default::default() };
    let outcome = run(&h.http, &h.cfg, &h.tokens, &h.store, &CancellationToken::new(), &h.video(), &after, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(outcome.video_id, "vidA");
    assert_eq!(outcome.earlier, Some(EarlierUpload { new_cut: false, metadata_changed: true }));
    // Nothing sent; the same file's video gets its captions.
    assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts, s.captions)), (1, 0, 1));
    assert!(h.store.load().is_none());
}

#[tokio::test]
async fn a_finished_session_of_an_earlier_cut_is_a_new_cut() {
    let h = Harness::new().await;
    let old_cut = vec![7u8; 5000];
    let uri = h.server.add_session(&old_cut, old_cut.len(), "vidOld");
    h.store.save(Some(&UploadSession::new(uri, "hash1", old_cut.len() as u64, "m").with_file_key("trimmed_1.mp4")));
    let after = AfterUpload { captions: Some("1\n00:00:00,000 --> 00:00:01,000\nhi\n".into()), ..Default::default() };
    let outcome = run(&h.http, &h.cfg, &h.tokens, &h.store, &CancellationToken::new(), &h.video(), &after, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(outcome.video_id, "vidOld");
    assert_eq!(outcome.earlier, Some(EarlierUpload { new_cut: true, metadata_changed: false }));
    // The old cut gets nothing of the new one, and the new cut isn't sent.
    assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts, s.captions)), (1, 0, 0));
    assert!(h.store.load().is_none());
}

#[tokio::test]
async fn an_unfinished_session_for_this_upload_resumes_from_its_range() {
    let h = Harness::new().await;
    let uri = h.server.add_session(&h.data, CHUNK as usize, "vidA");
    h.store.save(Some(&h.matching_session(uri)));
    assert_eq!(h.upload().await.unwrap(), "vidA");
    assert_eq!(h.server.stored(), h.data);
    assert_eq!(h.server.with(|s| s.bytes_stored), h.data.len() as u64 - CHUNK, "only the rest was sent");
    assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts)), (1, 3));
}

#[tokio::test]
async fn an_unfinished_session_for_something_else_is_dropped() {
    let h = Harness::new().await;
    let uri = h.server.add_session(&h.data, CHUNK as usize, "vidA");
    let s = h.matching_session(uri);
    h.store.save(Some(&UploadSession { metadata_hash: "old title".into(), ..s }));
    assert_eq!(h.upload().await.unwrap(), "vid2");
    assert_eq!(h.server.with(|s| (s.creates, s.queries)), (2, 1));
}

#[tokio::test]
async fn a_gone_session_is_dropped() {
    for code in [404, 410] {
        let h = Harness::new().await;
        let uri = h.server.add_session(&h.data, CHUNK as usize, "vidA");
        h.store.save(Some(&h.matching_session(uri)));
        h.server.with(|s| s.query_faults = vec![QueryFault::Status(code)].into());
        assert_eq!(h.upload().await.unwrap(), "vid2");
        h.assert_complete_once_in("s2");
    }
}

/// YouTube has every byte but never makes the video: asked once more, the
/// upload fails and keeps the session; the next upload asks twice, then
/// drops it, never sending a zero-length chunk. The one after starts anew.
#[tokio::test]
async fn a_session_that_has_everything_but_never_finishes_is_dropped() {
    let h = Harness::new().await;
    h.server.with(|s| s.stick_new_sessions = true);
    let err = h.upload().await.unwrap_err();
    assert_eq!(err, UploadError::Unfinished);
    assert_eq!(err.user_message(), error::UNFINISHED);
    assert!(h.store.load().is_some(), "kept for the next upload to check");
    let (puts, queries) = h.server.with(|s| (s.chunk_puts, s.queries));
    assert_eq!((puts, queries), (4, 1));

    let err = h.upload().await.unwrap_err();
    assert_eq!(err, UploadError::NeverFinished);
    assert_eq!(h.store.load(), None, "dropped");
    assert_eq!(h.server.with(|s| (s.chunk_puts, s.queries, s.creates)), (puts, queries + 2, 1), "nothing sent");

    h.server.with(|s| s.stick_new_sessions = false);
    assert_eq!(h.upload().await.unwrap(), "vid2");
}

/// A stored session for something else that has every byte is dropped
/// the same way, and a fresh upload goes ahead.
#[tokio::test]
async fn a_stuck_session_for_something_else_is_dropped_for_a_fresh_one() {
    let h = Harness::new().await;
    let uri = h.server.add_session(&h.data, h.data.len(), "vidA");
    h.server.with(|s| s.sessions.get_mut("s1").unwrap().stuck = true);
    let s = h.matching_session(uri);
    h.store.save(Some(&UploadSession { metadata_hash: "old title".into(), ..s }));
    assert_eq!(h.upload().await.unwrap(), "vid2");
    assert_eq!(h.server.with(|s| s.queries), 2);
}

#[tokio::test]
async fn an_unanswered_check_keeps_the_session_and_sends_nothing() {
    // Server errors, then a 401 that a refresh doesn't fix.
    for faults in [vec![QueryFault::Status(503); 4], vec![QueryFault::Status(401); 2]] {
        let h = Harness::new().await;
        let uri = h.server.add_session(&h.data, h.data.len(), "vidA");
        let stored = h.matching_session(uri);
        h.store.save(Some(&stored));
        h.server.with(|s| s.query_faults = faults.into());
        let err = h.upload().await.unwrap_err();
        assert!(matches!(err, UploadError::CheckFailed(_)), "{:?}", err);
        assert_eq!(err.user_message(), error::CHECK_FAILED);
        assert_eq!(h.store.load(), Some(stored), "kept");
        assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts)), (1, 0));
    }
}

#[tokio::test]
async fn an_offline_retrim_keeps_the_old_cuts_session() {
    let h = Harness::new().await;
    // Nothing listens there: offline.
    let stored = UploadSession::new("http://127.0.0.1:1/session/s1".into(), "hash1", 5000, "m").with_file_key("old cut");
    h.store.save(Some(&stored));
    let err = h.upload().await.unwrap_err();
    assert!(matches!(err, UploadError::CheckFailed(_)), "{:?}", err);
    assert_eq!(h.store.load(), Some(stored));
    assert_eq!(h.server.with(|s| s.creates), 0);
}

/// Cancel once the last chunk has reached the server.
async fn cancel_during_last_chunk(h: &Harness) -> Result<Uploaded, UploadError> {
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let server = h.server.clone();
    tokio::spawn(async move {
        server.wait_until(|s| s.chunk_puts >= 4).await;
        c.cancel();
    });
    h.upload_full(&cancel).await
}

#[tokio::test]
async fn cancel_during_the_last_chunk_that_arrived_reports_it_finished() {
    let mut h = Harness::new().await;
    h.cfg.stall_timeout = Duration::from_secs(30);
    let ok = || Fault::PartialStore(CHUNK as usize);
    h.faults(vec![ok(), ok(), ok(), Fault::StoreThenHang]);
    let up = cancel_during_last_chunk(&h).await.unwrap();
    assert_eq!((up.video_id.as_str(), up.before_cancel), ("vid1", true));
    assert!(h.store.load().is_none(), "recorded");
}

#[tokio::test]
async fn cancel_during_the_last_chunk_that_didnt_arrive_is_a_cancel() {
    let mut h = Harness::new().await;
    h.cfg.stall_timeout = Duration::from_secs(30);
    let ok = || Fault::PartialStore(CHUNK as usize);
    h.faults(vec![ok(), ok(), ok(), Fault::Stall]);
    assert_eq!(cancel_during_last_chunk(&h).await, Err(UploadError::Cancelled));
    assert!(h.store.load().is_some());
}

#[tokio::test]
async fn cancel_that_cant_check_keeps_the_session_as_maybe_finished() {
    let mut h = Harness::new().await;
    h.cfg.stall_timeout = Duration::from_secs(30);
    let ok = || Fault::PartialStore(CHUNK as usize);
    h.faults(vec![ok(), ok(), ok(), Fault::StoreThenHang]);
    h.server.with(|s| s.query_faults = vec![QueryFault::Hang].into());
    let started = std::time::Instant::now();
    let err = cancel_during_last_chunk(&h).await.unwrap_err();
    assert_eq!(err, UploadError::CancelledMaybeFinished);
    assert_eq!(err.user_message(), error::CANCELLED_MAYBE_FINISHED);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(h.store.load().is_some(), "kept");

    // The next upload settles it: finished, so nothing is sent again.
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.server.with(|s| (s.creates, s.chunk_puts)), (1, 4));
}

#[tokio::test]
async fn videos_update_sets_title_and_description() {
    let h = Harness::new().await;
    h.server.with(|s| s.token = "tok2".into());
    post::update_metadata_authed(&h.http, &h.cfg.endpoints, &h.tokens, "vidA", "New title", "New description")
        .await
        .unwrap();
    assert_eq!(h.tokens.refreshes.load(Ordering::SeqCst), 1, "refreshed after a 401");
    let body = h.server.with(|s| s.video_updates.clone()).pop().unwrap();
    assert_eq!(body["id"], "vidA");
    assert_eq!(body["snippet"]["title"], "New title");
    assert_eq!(body["snippet"]["description"], "New description");
    assert_eq!(body["snippet"]["categoryId"], "22");

    h.server.with(|s| s.videos_status = 403);
    assert!(post::update_metadata(&h.http, &h.cfg.endpoints, "tok2", "vidA", "t", "d").await.is_err());
}

#[tokio::test]
async fn a_308_that_never_moves_gives_up_with_backoff() {
    let h = Harness::new().await;
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::NoProgress, Fault::NoProgress, Fault::NoProgress, Fault::NoProgress]);
    let started = std::time::Instant::now();
    assert_eq!(h.upload().await, Err(UploadError::Stalled));
    assert!(started.elapsed() < Duration::from_secs(5));
    // max_attempts 4: three pauses, then it stops; the session is kept.
    assert_eq!(h.sleeps.lock().unwrap().len(), 3);
    assert_eq!(h.server.with(|s| s.chunk_puts), 5);
    assert!(h.store.load().is_some());
}

#[tokio::test]
async fn no_progress_failures_reset_when_the_offset_advances() {
    let mut h = Harness::new().await;
    h.cfg.max_attempts = 2;
    let stuck = || Fault::NoProgress;
    let ok = || Fault::PartialStore(CHUNK as usize);
    h.faults(vec![ok(), stuck(), ok(), stuck(), ok(), stuck()]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.sleeps.lock().unwrap().len(), 3);
}

// Mock fidelity: stalls, errors on the status query, Retry-After dates and
// which session URIs are used at all.

#[tokio::test]
async fn a_stall_mid_body_is_abandoned_and_resumed() {
    let h = Harness::new().await;
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::StallMidBody]);
    let started = std::time::Instant::now();
    assert_eq!(h.upload().await.unwrap(), "vid1");
    assert!(started.elapsed() < Duration::from_secs(5));
    h.assert_complete_once();
    assert_eq!(h.sleeps.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_stall_after_the_body_finds_the_chunk_kept() {
    let h = Harness::new().await;
    h.faults(vec![Fault::StoreThenHang]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    // The status query found the chunk; it wasn't sent again.
    assert_eq!(h.server.with(|s| (s.chunk_puts, s.queries)), (4, 1));
}

#[tokio::test]
async fn errors_on_the_status_query_mid_upload_are_retried() {
    let mut h = Harness::new().await;
    // A 401 on the query: the refresh gives the token the server wants.
    h.tokens.next = "tok1".into();
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::Status { code: 503, retry_after: None }]);
    h.server.with(|s| s.query_faults = vec![QueryFault::Status(500), QueryFault::Status(401)].into());
    assert_eq!(h.upload().await.unwrap(), "vid1");
    h.assert_complete_once();
    assert_eq!(h.tokens.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(h.server.with(|s| s.queries), 3);
}

#[tokio::test]
async fn retry_after_as_an_http_date() {
    let h = Harness::new().await;
    let when = (chrono::Utc::now() + chrono::Duration::seconds(30)).format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    h.faults(vec![Fault::Status { code: 503, retry_after: Some(when) }]);
    assert_eq!(h.upload().await.unwrap(), "vid1");
    let slept = h.sleeps.lock().unwrap()[0];
    assert!(slept > Duration::from_secs(25) && slept <= Duration::from_secs(30), "{:?}", slept);
}

#[tokio::test]
async fn a_session_uri_that_isnt_youtubes_is_never_contacted() {
    let h = Harness::new().await;
    let elsewhere = format!("{}/session/s1", h.server.base.replace("127.0.0.1", "localhost"));
    h.server.add_session(&h.data, CHUNK as usize, "vidA");
    h.store.save(Some(&h.matching_session(elsewhere)));
    assert_eq!(h.upload().await.unwrap(), "vid2");
    assert_eq!(h.server.with(|s| s.queries), 0);
}

/// Dock-Quit or a crash mid-chunk: the upload future is simply dropped (no
/// cancel, nothing cleaned up). The next app run, with the session read
/// back from library.json, continues from the server's Range.
#[tokio::test]
async fn a_quit_mid_chunk_only_pauses_the_upload() {
    let mut h = Harness::new().await;
    h.cfg.stall_timeout = Duration::from_secs(30);
    h.faults(vec![Fault::PartialStore(CHUNK as usize), Fault::StallMidBody]);
    let server = h.server.clone();
    let mid_second_chunk = async move { server.wait_until(|s| s.mid_body_stalls >= 1).await };
    tokio::select! {
        r = h.upload() => panic!("the upload should still be running: {:?}", r),
        _ = mid_second_chunk => {} // the upload future is dropped here
    }
    assert_eq!(h.server.with(|s| s.sessions["s1"].data.len()), CHUNK as usize);

    // A new app run: the session as saved in library.json, a new client.
    let saved = serde_json::to_string(&h.store.load().expect("the session was saved when it was created")).unwrap();
    let store = MemoryStore::default();
    store.save(Some(&serde_json::from_str(&saved).unwrap()));
    let http = build_client();
    let tokens = FakeTokens::new();
    let uploader = Uploader { http: &http, cfg: &h.cfg, tokens: &tokens, cancel: &CancellationToken::new() };
    let up = uploader.upload(&store, &h.video(), &|_, _| {}).await.unwrap();
    assert_eq!(up.video_id, "vid1");
    h.assert_complete_once();
    // Asked where to continue, then sent only the rest.
    assert_eq!(h.server.with(|s| (s.creates, s.queries, s.chunk_puts)), (1, 1, 5));
    assert!(store.load().is_none());
}

/// Upload (with a retry, a refused token and a refused thumbnail), token
/// refreshes (one fine, one refused with a body full of secrets) and a
/// transcription (with a failed poll), all on local mocks: no token, key,
/// auth code, client secret or session URI reaches a log line, neither as
/// the app writes it nor as the call site logged it.
#[tokio::test]
async fn nothing_secret_reaches_the_log() {
    use crate::state::{AppState, YouTubeAuth};
    crate::logging::capture::install();
    const ACCESS: &str = "ya29.e2e-access-first-0001";
    const ACCESS_NEXT: &str = "ya29.e2e-access-second-0002";
    const REFRESHED: &str = "ya29.e2e-access-refreshed-0003";
    const REFRESH: &str = "1//e2e-refresh-token-0004";
    const SECRET: &str = "GOCSPX-e2e-client-secret-0005";
    const CODE: &str = "4/0e2e-auth-code-0006";
    const MODAL_KEY: &str = "modal-e2e-key-0007";

    // The upload.
    let mut h = Harness::new().await;
    h.tokens = FakeTokens { current: Mutex::new(ACCESS.into()), next: ACCESS_NEXT.into(), refreshes: AtomicU32::new(0) };
    h.server.with(|s| {
        s.token = ACCESS.into();
        s.thumbnail_status = 403;
    });
    h.faults(vec![
        Fault::Status { code: 503, retry_after: None },
        Fault::PartialStore(CHUNK as usize),
        Fault::ExpireToken(ACCESS_NEXT.into()),
    ]);
    let cancel = CancellationToken::new();
    let progress = |_: u64, _: u64| {};
    let after = AfterUpload { thumbnail: Some(Thumbnail { data: vec![1, 2, 3], mime: "image/jpeg" }), captions: None, playlist_id: None };
    let outcome = run(&h.http, &h.cfg, &h.tokens, &h.store, &cancel, &h.video(), &after, &progress).await.unwrap();
    assert_eq!(outcome.warnings.len(), 1, "the thumbnail was refused");
    let session_uri = format!("{}/session/s1", h.server.base);

    // Token refreshes: one that works, one Google refuses.
    let mut state = AppState::for_test();
    state.settings.youtube_auth = Some(YouTubeAuth {
        access_token: Some(ACCESS.into()),
        refresh_token: Some(REFRESH.into()),
        expires_at: Some(0),
        channel_name: Some("Youth".into()),
        channel_id: Some("UC1".into()),
    });
    let state = Arc::new(tokio::sync::Mutex::new(state));
    let credentials = || Ok(crate::youtube::YouTubeCredentials { client_id: "client".into(), client_secret: SECRET.into() });
    let url = format!("{}/token", h.server.base);
    let lock = tokio::sync::Mutex::new(());
    h.server.with(|s| s.token_reply = (200, format!(r#"{{"access_token":"{}","expires_in":3600}}"#, REFRESHED)));
    assert_eq!(crate::commands::access_token_with(&state, true, credentials, &url, &lock).await.unwrap(), REFRESHED);
    h.server.with(|s| {
        s.token_reply = (400, format!(r#"{{"error":"invalid_grant","error_description":"{} {} {}"}}"#, REFRESH, CODE, SECRET))
    });
    assert!(crate::commands::access_token_with(&state, true, credentials, &url, &lock).await.is_err());

    // A transcription whose first poll fails with a body full of secrets.
    use crate::modal::tests::{mock, reply, Act, RESULT};
    let leak = format!("{} {} {}", MODAL_KEY, ACCESS, CODE);
    let (modal_url, _) = mock(move |method, _, n| match (method, n) {
        ("POST", _) => Act::Reply(reply("303 See Other", "Location: /result/1\r\n", "")),
        (_, 1) => Act::Reply(reply("502 Bad Gateway", "", &leak)),
        _ => Act::Reply(reply("200 OK", "", RESULT)),
    })
    .await;
    let audio = h._dir.path().join("audio.ogg");
    std::fs::write(&audio, b"not really audio").unwrap();
    let mut settings = crate::state::Settings::default();
    settings.modal_api_key = Some(MODAL_KEY.into());
    crate::logging::register_settings(&settings);
    let transcript = crate::modal::transcribe_audio(&audio.to_string_lossy(), &modal_url, Some(MODAL_KEY), None).await.unwrap();
    assert_eq!(transcript.full_text, "Hi");

    let lines = crate::logging::capture::lines();
    let ours = |text: &str| lines.iter().any(|(line, _)| line.contains(text));
    assert!(ours("Video uploaded: vid1"), "the flows were logged");
    assert!(ours("Thumbnail failed: HTTP 403"));
    assert!(ours("Renewing the YouTube sign-in failed: auth: invalid_grant"));
    assert!(ours("Transcription done in"));
    for (line, raw) in &lines {
        for secret in [ACCESS, ACCESS_NEXT, REFRESHED, REFRESH, SECRET, CODE, MODAL_KEY, session_uri.as_str(), "/session/s1"] {
            assert!(!line.contains(secret), "{} in the log: {}", secret, line);
            assert!(!raw.contains(secret), "{} logged at the call site: {}", secret, raw);
        }
        assert!(!line.contains("upload_id="), "{}", line);
    }
}
