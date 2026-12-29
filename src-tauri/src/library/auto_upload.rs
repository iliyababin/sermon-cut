//! Uploading a new recording by itself (Settings → "Upload new recordings
//! automatically", on by default).
//!
//! When a recording that auto-process picked up is processed for the first
//! time, it's offered for upload if everything the upload needs is there
//! (see `auto_upload_blocker`): a countdown starts, and the webview, which
//! renders the thumbnail, starts the upload when it ends
//! (`start_auto_upload`) unless the user cancelled it or opened the review
//! first. Otherwise the card says why it waits.
//!
//! Offers live for this session only: one pending at quit is dropped, never
//! resumed by itself on the next start.

use super::*;

/// How long the card counts down before the upload starts.
pub const AUTO_UPLOAD_DELAY_MS: i64 = 2 * 60 * 1000;

/// A recording's automatic upload, as its card shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoUpload {
    /// When the upload starts (ms since the epoch), unless cancelled.
    pub starts_at: Option<i64>,
    /// Why it won't start by itself (then `starts_at` is None).
    pub blocked: Option<String>,
}

/// What the automatic upload of a just-processed recording depends on.
#[derive(Debug, Clone, Default)]
pub struct AutoUploadFacts {
    pub planning_center_signed_in: bool,
    pub service_type_chosen: bool,
    pub plan_matched: bool,
    pub sermon_found: bool,
    pub has_title: bool,
    pub has_preacher: bool,
    pub youtube_signed_in: bool,
    /// It (or the same file under another name) was uploaded before, or an
    /// upload of it was started.
    pub uploaded: bool,
}

/// Why a recording won't upload by itself, or None if it may.
pub fn auto_upload_blocker(f: &AutoUploadFacts) -> Option<&'static str> {
    if f.uploaded {
        Some("it was uploaded before")
    } else if !f.planning_center_signed_in {
        Some("not signed in to Planning Center")
    } else if !f.service_type_chosen {
        Some("no Planning Center service chosen in Settings")
    } else if !f.plan_matched {
        Some("no Planning Center match")
    } else if !f.sermon_found {
        Some("the AI didn't find the sermon")
    } else if !f.has_preacher {
        Some("no speaker name")
    } else if !f.has_title {
        Some("no title")
    } else if !f.youtube_signed_in {
        Some("not signed in to YouTube")
    } else {
        None
    }
}

fn blocked_message(reason: &str) -> String {
    format!("Not uploaded automatically: {}.", reason)
}

fn filled(s: Option<&String>) -> bool {
    s.is_some_and(|s| !s.trim().is_empty())
}

impl Inner {
    /// The offer the card shows: only while the video waits for review.
    pub(super) fn auto_upload_of(&self, e: &Entry) -> Option<AutoUpload> {
        let offer = self.auto_uploads.get(&e.id)?;
        (self.status_of(e) == ViewStatus::ReadyForReview).then(|| offer.clone())
    }
}

impl Library {
    /// Whether the job just run for `id` was its first processing, queued
    /// by auto-process: only those are offered for upload. Call it before
    /// `finish_job`.
    pub(super) fn ran_as_new_recording(&self, id: &str) -> bool {
        let g = self.inner();
        g.running.as_ref().is_some_and(|r| r.id == id && r.previous == EntryStatus::New)
            && g.entry(id).is_ok_and(|e| e.auto_queued)
    }

    /// After a new recording's first processing: start its countdown, or
    /// say why it won't upload by itself.
    pub async fn offer_auto_upload(&self, app_state: &AppStateHandle, id: &str) {
        let (on, planning_center, service_type_chosen, youtube) = {
            let s = app_state.lock().await;
            (
                s.settings.auto_upload,
                s.settings.planning_center_auth.as_ref().is_some_and(|a| a.signed_in()),
                s.settings.planning_center_service_type.is_some(),
                s.settings.youtube_auth.as_ref().is_some_and(|a| a.refresh_token.is_some() || a.access_token.is_some()),
            )
        };
        if !on {
            return;
        }
        let Ok((dir, hash, uploaded)) = self.with_entry(id, |g, paths| {
            let e = g.entry(id)?;
            let uploaded = !e.uploads.is_empty() || e.upload_session.is_some() || g.duplicate_upload(id, &e.fingerprint.hash).is_some();
            Ok((paths.video_dir(id)?, e.fingerprint.hash.clone(), uploaded))
        }) else {
            return;
        };
        let read = blocking(move || {
            let data = manifest::load_video_data(&dir);
            let transcription = manifest::load_transcript(&dir).filter(|t| t.file_hash == hash).map(|t| t.transcription);
            (manifest::load_plan(&dir, &hash), data.review, transcription)
        });
        let Ok((plan, review, transcription)) = read.await else { return };
        let plan_matched = plan.is_some();
        let plan_speaker = plan.and_then(|p| p.main_speaker);
        let t = transcription.as_ref();
        let facts = AutoUploadFacts {
            planning_center_signed_in: planning_center,
            service_type_chosen,
            plan_matched,
            sermon_found: t.is_some_and(|t| t.sermon_start.is_some() && t.sermon_end.is_some()),
            has_title: filled(review.title.as_ref().or(t.and_then(|t| t.suggested_title.as_ref()))),
            // The same order the review fills the speaker in (prefill.ts).
            has_preacher: filled(
                review.preacher.as_ref().or(plan_speaker.as_ref()).or(t.and_then(|t| t.suggested_preacher.as_ref())),
            ),
            youtube_signed_in: youtube,
            uploaded,
        };
        let blocker = auto_upload_blocker(&facts);
        let offer = AutoUpload {
            starts_at: blocker.is_none().then(|| chrono::Utc::now().timestamp_millis() + AUTO_UPLOAD_DELAY_MS),
            blocked: blocker.map(blocked_message),
        };
        self.inner().auto_uploads.insert(id.to_string(), offer);
        match blocker {
            None => log::info!("Uploading {} automatically in {} s unless cancelled", id, AUTO_UPLOAD_DELAY_MS / 1000),
            Some(why) => log::info!("Not uploading {} automatically: {}", id, why),
        }
    }

    /// Cancel a countdown ("Cancel", "Review first", or an edit in the
    /// review). Nothing to cancel is fine.
    pub fn cancel_auto_upload(&self, id: &str) {
        let removed = self.inner().auto_uploads.remove(id).is_some_and(|o| o.starts_at.is_some());
        if removed {
            log::info!("Automatic upload of {} cancelled", id);
        }
    }

    /// The countdown ended: claim the upload, if it's still on and still
    /// may go (`auto_upload` on, YouTube signed in, the video idle, waiting
    /// for review and never uploaded). Claimed or refused, it's never
    /// offered again this session; a refusal shows on the card.
    pub async fn start_auto_upload(&self, app_state: &AppStateHandle, id: &str) -> Result<(), String> {
        let (on, youtube) = {
            let s = app_state.lock().await;
            (s.settings.auto_upload, s.settings.youtube_auth.as_ref().is_some_and(|a| a.refresh_token.is_some() || a.access_token.is_some()))
        };
        let now = chrono::Utc::now().timestamp_millis();
        let mut g = self.inner();
        let Some(starts_at) = g.auto_uploads.get(id).and_then(|o| o.starts_at) else {
            return Err("This video's automatic upload was cancelled.".into());
        };
        // A second early at most (the webview's clock is the same one).
        if now + 1000 < starts_at {
            return Err("It isn't time for this video's automatic upload yet.".into());
        }
        let refusal = (|| {
            if !on {
                return Some("it was turned off in Settings");
            }
            if !youtube {
                return Some("not signed in to YouTube");
            }
            let e = g.entry(id).ok()?;
            if !e.uploads.is_empty() || e.upload_session.is_some() {
                return Some("it was uploaded before");
            }
            if g.is_busy(id) || g.status_of(e) != ViewStatus::ReadyForReview {
                return Some("the video was busy");
            }
            None
        })();
        match refusal {
            Some(why) => {
                g.auto_uploads.insert(id.to_string(), AutoUpload { starts_at: None, blocked: Some(blocked_message(why)) });
                drop(g);
                log::info!("Not uploading {} automatically: {}", id, why);
                Err(blocked_message(why))
            }
            None => {
                g.auto_uploads.remove(id);
                drop(g);
                log::info!("Starting the automatic upload of {}", id);
                Ok(())
            }
        }
    }

    /// The automatic upload didn't get going or failed: the card says so.
    pub fn auto_upload_failed(&self, id: &str, message: &str) {
        let message: String = message.chars().take(300).collect();
        let blocked = if message.starts_with("Not uploaded automatically") {
            message
        } else {
            format!("The automatic upload didn't finish: {}", message)
        };
        self.inner().auto_uploads.insert(id.to_string(), AutoUpload { starts_at: None, blocked: Some(blocked) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::processed_library;
    use crate::state::YouTubeAuth;

    fn ready() -> AutoUploadFacts {
        AutoUploadFacts {
            planning_center_signed_in: true,
            service_type_chosen: true,
            plan_matched: true,
            sermon_found: true,
            has_title: true,
            has_preacher: true,
            youtube_signed_in: true,
            uploaded: false,
        }
    }

    #[test]
    fn everything_must_be_there_to_upload_by_itself() {
        assert_eq!(auto_upload_blocker(&ready()), None);
        let cases: [(fn(&mut AutoUploadFacts), &str); 8] = [
            (|f| f.uploaded = true, "it was uploaded before"),
            (|f| f.planning_center_signed_in = false, "not signed in to Planning Center"),
            (|f| f.service_type_chosen = false, "no Planning Center service chosen in Settings"),
            (|f| f.plan_matched = false, "no Planning Center match"),
            (|f| f.sermon_found = false, "the AI didn't find the sermon"),
            (|f| f.has_preacher = false, "no speaker name"),
            (|f| f.has_title = false, "no title"),
            (|f| f.youtube_signed_in = false, "not signed in to YouTube"),
        ];
        for (change, why) in cases {
            let mut f = ready();
            change(&mut f);
            assert_eq!(auto_upload_blocker(&f), Some(why));
        }
        assert_eq!(blocked_message("no Planning Center match"), "Not uploaded automatically: no Planning Center match.");
    }

    fn plan() -> PlanMatch {
        PlanMatch {
            plan_id: "9001".into(),
            service_type_id: "11".into(),
            service_type: "Youth Service".into(),
            plan_title: None,
            starts_at: "2026-12-23T03:30:00+00:00".into(),
            plan_url: "https://services.planningcenteronline.com/plans/9001".into(),
            context: "Main Sermon | Peter Sample".into(),
            main_speaker: None,
        }
    }

    /// A processed library whose one video was matched, transcribed with a
    /// sermon, title and speaker, and an app signed in to both services with
    /// its service chosen.
    fn matched() -> (tempfile::TempDir, Arc<Library>, String, AppStateHandle) {
        let (t, lib, id, dir) = processed_library();
        let hash = lib.inner().entry(&id).unwrap().fingerprint.hash.clone();
        let transcription = TranscriptionResult {
            segments: vec![],
            full_text: String::new(),
            sermon_start: Some(60.0),
            sermon_end: Some(1800.0),
            suggested_title: Some("The Light".into()),
            suggested_description: None,
            suggested_chapters: None,
            suggested_preacher: Some("Peter Sample".into()),
            analysis_error: None,
            no_sermon_reason: None,
        };
        manifest::save_transcript(&dir, &TranscriptFile { file_hash: hash.clone(), transcription }).unwrap();
        manifest::save_plan(&dir, &PlanFile { file_hash: hash, plan: plan() }).unwrap();
        let mut s = AppState::for_test();
        s.settings.youtube_auth = Some(YouTubeAuth { refresh_token: Some("r".into()), ..Default::default() });
        s.settings.planning_center_auth =
            Some(crate::state::PlanningCenterAuth { refresh_token: Some("p".into()), ..Default::default() });
        s.settings.planning_center_service_type = Some("11".into());
        (t, lib, id, Arc::new(tokio::sync::Mutex::new(s)))
    }

    fn offer(lib: &Library, id: &str) -> Option<AutoUpload> {
        let g = lib.inner();
        g.auto_upload_of(g.entry(id).unwrap())
    }

    #[tokio::test]
    async fn a_matched_recording_counts_down_and_is_claimed_once() {
        let (_t, lib, id, state) = matched();
        lib.offer_auto_upload(&state, &id).await;
        let o = offer(&lib, &id).unwrap();
        let starts = o.starts_at.unwrap();
        assert!(o.blocked.is_none());
        assert!((starts - chrono::Utc::now().timestamp_millis() - AUTO_UPLOAD_DELAY_MS).abs() < 5000);
        // Not yet.
        assert!(lib.start_auto_upload(&state, &id).await.unwrap_err().contains("isn't time"));
        lib.inner().auto_uploads.get_mut(&id).unwrap().starts_at = Some(0);
        lib.start_auto_upload(&state, &id).await.unwrap();
        assert_eq!(offer(&lib, &id), None);
        assert!(lib.start_auto_upload(&state, &id).await.is_err(), "only once");
    }

    #[tokio::test]
    async fn a_cancelled_countdown_never_starts() {
        let (_t, lib, id, state) = matched();
        lib.offer_auto_upload(&state, &id).await;
        lib.cancel_auto_upload(&id);
        assert_eq!(offer(&lib, &id), None);
        assert!(lib.start_auto_upload(&state, &id).await.unwrap_err().contains("cancelled"));
    }

    #[tokio::test]
    async fn without_a_match_it_waits_and_says_why() {
        let (_t, lib, id, state) = matched();
        let dir = lib.inner().paths.as_ref().unwrap().video_dir(&id).unwrap();
        std::fs::remove_file(dir.join(manifest::PLAN_FILE)).unwrap();
        lib.offer_auto_upload(&state, &id).await;
        let o = offer(&lib, &id).unwrap();
        assert_eq!((o.starts_at, o.blocked.as_deref()), (None, Some("Not uploaded automatically: no Planning Center match.")));
        // A blocked one isn't started either.
        assert!(lib.start_auto_upload(&state, &id).await.is_err());
    }

    #[tokio::test]
    async fn the_speaker_from_the_plans_team_is_enough() {
        let (_t, lib, id, state) = matched();
        let dir = lib.inner().paths.as_ref().unwrap().video_dir(&id).unwrap();
        let hash = lib.inner().entry(&id).unwrap().fingerprint.hash.clone();
        let mut t = manifest::load_transcript(&dir).unwrap();
        t.transcription.suggested_preacher = None;
        manifest::save_transcript(&dir, &t).unwrap();
        // Neither the AI nor the plan's team names one: it waits.
        lib.offer_auto_upload(&state, &id).await;
        assert_eq!(offer(&lib, &id).unwrap().blocked.as_deref(), Some("Not uploaded automatically: no speaker name."));
        // The team does.
        let plan = PlanMatch { main_speaker: Some("Peter Sample".into()), ..plan() };
        manifest::save_plan(&dir, &PlanFile { file_hash: hash, plan }).unwrap();
        lib.offer_auto_upload(&state, &id).await;
        assert!(offer(&lib, &id).unwrap().starts_at.is_some());
    }

    #[tokio::test]
    async fn turned_off_nothing_is_offered() {
        let (_t, lib, id, state) = matched();
        state.lock().await.settings.auto_upload = false;
        lib.offer_auto_upload(&state, &id).await;
        assert_eq!(offer(&lib, &id), None);
    }

    #[tokio::test]
    async fn the_end_of_the_countdown_checks_again() {
        let (_t, lib, id, state) = matched();
        lib.offer_auto_upload(&state, &id).await;
        lib.inner().auto_uploads.get_mut(&id).unwrap().starts_at = Some(0);
        // Signed out of YouTube meanwhile.
        state.lock().await.settings.youtube_auth = None;
        let err = lib.start_auto_upload(&state, &id).await.unwrap_err();
        assert_eq!(err, "Not uploaded automatically: not signed in to YouTube.");
        assert_eq!(offer(&lib, &id).unwrap().blocked.as_deref(), Some(err.as_str()));
    }

    #[tokio::test]
    async fn only_a_new_recordings_first_auto_processing_counts() {
        let (_t, lib, id, _state) = matched();
        let running = |previous: EntryStatus| Running {
            id: id.clone(),
            stage: ProcessingStage::Complete,
            progress: 100.0,
            message: String::new(),
            cancel: CancellationToken::new(),
            previous,
            committing: false,
            late_cancel: false,
        };
        lib.inner().running = Some(running(EntryStatus::New));
        assert!(!lib.ran_as_new_recording(&id), "not queued by auto-process");
        lib.inner().entry_mut(&id).unwrap().auto_queued = true;
        assert!(lib.ran_as_new_recording(&id));
        // A reprocess, or a retry after an error.
        for previous in [EntryStatus::ReadyForReview, EntryStatus::Done, EntryStatus::Error] {
            lib.inner().running = Some(running(previous));
            assert!(!lib.ran_as_new_recording(&id));
        }
    }

    #[tokio::test]
    async fn an_uploaded_video_isnt_offered() {
        let (_t, lib, id, state) = matched();
        lib.inner().entry_mut(&id).unwrap().uploads.push(UploadRecord {
            url: "https://youtu.be/x".into(),
            uploaded_at: String::new(),
            file_hash: String::new(),
            privacy: None,
            playlist_id: None,
            video_id: None,
            warnings: vec![],
        });
        lib.offer_auto_upload(&state, &id).await;
        // It waits, saying why.
        assert!(lib.inner().auto_uploads.get(&id).unwrap().blocked.as_deref().unwrap().contains("uploaded before"));
    }
}
