//! The only writer of session state. Slow work is polled alongside input and
//! HUD events. A second operation cannot start until the first one has drained.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use futures::{StreamExt, future::BoxFuture, stream::BoxStream};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::desktop::{InputEvent, InputKind, InputSource, accessibility::Element};
use crate::models::{BrainEvent, BrainInput, Ctx, Output, SpeechEvent};
use crate::overlay::{HudContext, HudCue, HudCueKind, HudPhase, OverlayEvent, PillState, Scene};

use super::{work::Work, *};
use SessionState::*;

mod aim;
mod dialogue;
use dialogue::{BrainStep, Destination, Dialogue, Microphone};
mod feedback;
use feedback::ActionFeedback;
mod review;
use review::Pending;

const MAX_AUDIO_CHUNKS: usize = 512;
const MAX_AUDIO_SAMPLES: usize = 24_000 * 60;
/// How long a session that is spoken to stays without its microphone.
const REOPEN_MICROPHONE: Duration = Duration::from_secs(2);

type Job = BoxFuture<'static, (Work, Completion)>;

enum TurnWork {
    Dialogue(Result<BrainStep, String>),
    Playback(Result<(), AudioError>),
    Job(Box<Work>, Completion),
    Speech(Option<Result<SpeechEvent, ModelError>>),
}

async fn next_work(
    dialogue: &mut Option<Dialogue>,
    playback: &mut Option<BoxFuture<'static, Result<(), AudioError>>>,
    job: &mut Option<Job>,
    speech: &mut Option<Microphone>,
    has_pending: bool,
    hands_free: bool,
) -> TurnWork {
    let has_job = job.is_some();
    let busy = has_job || playback.is_some() || has_pending;
    let has_dialogue = dialogue.is_some();
    // A spoken session hears the answer to its own question.
    let speech_ready =
        speech.is_some() && (!has_pending || hands_free) && (!has_job || has_dialogue);
    let audio_sink = dialogue
        .as_ref()
        .filter(|_| playback.is_some() && speech_ready)
        .map(|brain| brain.input.clone());
    let poll_dialogue = async {
        dialogue
            .as_mut()
            .unwrap()
            .next_event(has_job, has_pending, busy)
            .await
    };
    let poll_speech = async {
        if let Some(input) = audio_sink {
            // We are the only producer. Wait for space for this PCM
            // chunk plus the outstanding tool result and its frame, but do not
            // let a closed brain channel impersonate microphone EOF.
            let _ = input.reserve_many(3).await;
        }
        speech.as_mut().unwrap().events.next().await
    };
    if busy {
        tokio::select! {
            biased;
            // Urgent withdrawals and errors must preempt busy work.
            event = poll_dialogue, if has_dialogue => TurnWork::Dialogue(event),
            result = async { playback.as_mut().unwrap().await }, if playback.is_some() => {
                TurnWork::Playback(result)
            }
            (work, completion) = async { job.as_mut().unwrap().await }, if job.is_some() => {
                TurnWork::Job(Box::new(work), completion)
            }
            event = poll_speech, if speech_ready => TurnWork::Speech(event),
        }
    } else {
        tokio::select! {
            biased;
            // While idle, queued user speech wins over an ordinary Brain completion.
            event = poll_speech, if speech_ready => TurnWork::Speech(event),
            event = poll_dialogue, if has_dialogue => TurnWork::Dialogue(event),
        }
    }
}

enum Completion {
    Prompt(Option<Reply<()>>, Result<BrainInput, ControlError>),
    Proposed(Destination, Result<(), ControlError>),
    Rechecked(Destination, Result<Gate, ControlError>),
    Submitted(Destination, Result<ResultMsg, ControlError>),
    Observed(Reply<Observation>, Result<Observation, ControlError>),
    Annotated(
        Destination,
        Result<Vec<OverlayShape>, ControlError>,
        Option<ResultMsg>,
    ),
}

pub(super) struct Owner {
    status: ControlStatus,
    events: broadcast::Sender<SessionEvent>,
    job: Option<Job>,
    last: Option<Observation>,
    capture_request: CaptureRequest,
    token: CancellationToken,
    config: ControlConfig,
    desktop: Arc<dyn DesktopBackend>,
    overlay: Arc<dyn Overlay>,
    audio: Option<Arc<dyn AudioBackend>>,
    models: ModelBundle,
    shapes: Vec<OverlayShape>,
    last_escape: Option<Instant>,
    takeover_until: Option<Instant>,
    repeats: gate::RepeatGuard,
    /// Controls numbered by the last listing, for "#n" queries.
    listed: Vec<Element>,
    pending: Option<Pending>,
    active_command: Option<String>,
    hud_command: Option<Arc<str>>,
    hud_seq: Arc<AtomicU64>,
    has_partial: bool,
    review_observation: Option<u64>,
    instant_turn: bool,
    audio_queue: VecDeque<Vec<i16>>,
    dialogue: Option<Dialogue>,
    speech: Option<Microphone>,
    hearing: Arc<Hearing>,
    reopen_at: Option<Instant>,
    /// The words being read put an end to some work.
    cut_short: bool,
    /// The request in hand, until something is done about it.
    untouched: Option<Arc<str>>,
    /// Why the last sentence could not be read.
    speech_error: Option<String>,
    playback: Option<BoxFuture<'static, Result<(), AudioError>>>,
}

/// Whether the microphone gives sound. Only its reader can tell.
#[derive(Default)]
struct Hearing {
    lost: AtomicBool,
    back: Notify,
}

impl Owner {
    pub(super) fn new(
        config: ControlConfig,
        desktop: Arc<dyn DesktopBackend>,
        overlay: Arc<dyn Overlay>,
        audio: Option<Arc<dyn AudioBackend>>,
        models: ModelBundle,
    ) -> Self {
        Self {
            events: broadcast::channel(256).0,
            status: ControlStatus {
                session_id: Uuid::new_v4().to_string(),
                generation_id: 1,
                scene_revision: 0,
                observation_id: None,
                next_seq: 1,
                state: Ready,
                review_id: None,
            },
            token: CancellationToken::new(),
            job: None,
            last: None,
            capture_request: config.capture.clone(),
            config,
            desktop,
            overlay,
            audio,
            models,
            shapes: Vec::new(),
            last_escape: None,
            takeover_until: None,
            listed: Vec::new(),
            repeats: gate::RepeatGuard::default(),
            pending: None,
            active_command: None,
            hud_command: None,
            hud_seq: Arc::default(),
            has_partial: false,
            review_observation: None,
            instant_turn: false,
            audio_queue: VecDeque::new(),
            dialogue: None,
            speech: None,
            hearing: Arc::default(),
            reopen_at: None,
            cut_short: false,
            untouched: None,
            speech_error: None,
            playback: None,
        }
    }

    pub(super) async fn run(
        mut self,
        mut controls: mpsc::Receiver<Control>,
        mut requests: mpsc::Receiver<Request>,
        inputs: BoxStream<'static, Result<InputEvent, DesktopError>>,
        hud: BoxStream<'static, Result<OverlayEvent, OverlayError>>,
    ) {
        let mut inputs = inputs.fuse();
        let mut hud = hud.fuse();
        let mut state = self.status.state;
        loop {
            let draining_audio = self.finish_if_idle().await;
            if state != self.status.state {
                state = self.status.state;
                let _ = self.events.send(SessionEvent::State(state));
            }
            let deadline = self
                .pending
                .as_ref()
                .map(|review| review.prompt.deadline)
                .or_else(|| self.dialogue.as_ref().map(|brain| brain.deadline))
                .filter(|_| !self.only_speaking());
            let backlogged = self.dialogue.as_ref().and_then(Dialogue::backlogged);
            let has_pending = self.pending.is_some();
            let hands_free = self.hands_free();
            // Whatever closed its microphone, a spoken session opens another.
            let deaf = hands_free
                && self.speech.is_none()
                && !matches!(self.status.state, Editing | Terminated);
            self.reopen_at = deaf.then(|| {
                self.reopen_at
                    .unwrap_or_else(|| Instant::now() + REOPEN_MICROPHONE)
            });
            let reopen_at = self.reopen_at;
            let hearing = self.hearing.clone();
            let can_request = self.job.is_none();
            let has_work = self.dialogue.is_some()
                || self.job.is_some()
                || self.playback.is_some()
                || (self.speech.is_some() && (!has_pending || hands_free));
            tokio::select! {
                biased;
                _ = async { tokio::time::sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                    self.pause_with_error(if has_pending {
                        "Confirmation expired. The action was cancelled.".into()
                    } else {
                        ModelError::DeadlineExceeded.to_string()
                    }).await;
                }
                Some(input) = inputs.next() => match input {
                    Ok(event) => self.input(event).await,
                    Err(_) => { let _ = self.interrupt(Terminated).await; }
                },
                Some(event) = hud.next() => match event {
                    Ok(event) => self.overlay_event(event).await,
                    Err(_) => { let _ = self.interrupt(Terminated).await; }
                },
                control = controls.recv() => match control {
                    Some(control) => self.control(control).await,
                    None => break,
                },
                work = next_work(
                    &mut self.dialogue,
                    &mut self.playback,
                    &mut self.job,
                    &mut self.speech,
                    has_pending,
                    hands_free,
                ), if has_work => match work {
                    TurnWork::Dialogue(event) => self.brain_event(event).await,
                    TurnWork::Playback(result) => {
                        self.playback = None;
                        if let Err(error) = result {
                            self.pause_with_error(error).await;
                        } else {
                            self.start_playback();
                        }
                    }
                    TurnWork::Job(work, completion) => {
                        let work = *work;
                        self.job = None;
                        self.active_command = None;
                        self.review_observation = match completion {
                            Completion::Rechecked(..) => self.status.observation_id,
                            _ => None,
                        };
                        self.last = work.last;
                        self.capture_request = work.capture_request;
                        self.status.observation_id = self.last.as_ref().map(|o| o.observation_id);
                        match (work.marker, completion) {
                            (Some(marker), Completion::Submitted(reply, Ok(receipt))) => {
                                self.annotate(reply, vec![marker], Some(receipt));
                            }
                            (_, completion) => self.complete(completion).await,
                        }
                    }
                    TurnWork::Speech(speech) => self.speech_event(speech).await,
                },
                permit = async { backlogged.as_ref().unwrap().reserve().await }, if backlogged.is_some() => {
                    // Release the reservation before the sole producer drains feedback first.
                    drop(permit);
                    self.dialogue.as_mut().unwrap().flush_input();
                }
                request = requests.recv(), if can_request => match request {
                    Some(Request::Submit(queued_at, envelope, update, reply)) => {
                        let reply = Destination { queued: queued_at.elapsed(), ..reply.into() };
                        self.submit(envelope, update, reply).await;
                    }
                    Some(Request::Observe(request, reply)) => {
                        if blocked(self.status.state) {
                            let _ = reply.send(Err(ControlError::Blocked(self.status.state)));
                            continue;
                        }
                        let mut work = self.work();
                        self.job = Some(Box::pin(async move {
                            let result = work.capture(request).await;
                            (work, Completion::Observed(reply, result))
                        }));
                    }
                    Some(Request::Controls(reply)) => {
                        let listed = if blocked(self.status.state) {
                            Err(ControlError::Blocked(self.status.state))
                        } else {
                            Ok(self.list().await)
                        };
                        let _ = reply.send(listed);
                    }
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_millis(50)), if draining_audio => {}
                _ = async { tokio::time::sleep_until(reopen_at.unwrap()).await }, if reopen_at.is_some() => {
                    self.reopen_at = None;
                    if self.status.state == Paused {
                        let _ = self.resume().await;
                    } else {
                        self.listen();
                    }
                }
                () = hearing.back.notified() => {
                    if self.status.state == Ready && self.speech.is_some() {
                        self.status.state = Listening;
                        let _ = self.present().await;
                    }
                }
            }
        }
        let _ = self.interrupt(Terminated).await;
    }

    async fn control(&mut self, control: Control) {
        match control {
            Control::Confirm(id, reply) => self.confirm_review(id, reply.into()).await,
            Control::Cancel(id, reply) => {
                let _ = reply.send(self.cancel_review(id).await);
            }
            Control::Status(reply) => {
                let _ = reply.send(Ok(self.status.clone()));
            }
            Control::Subscribe(reply) => {
                let _ = reply.send(Ok(self.events.subscribe()));
            }
            Control::Stop(reply) => {
                let _ = reply.send(self.interrupt(Terminated).await);
            }
            Control::BeginEdit(reply) => {
                let _ = reply.send(self.begin_edit().await);
            }
            Control::Resume(reply) => {
                let _ = reply.send(self.resume().await);
            }
            Control::Interrupt(envelope, update, reply) => {
                self.submit(envelope, update, reply.into()).await;
            }
            Control::Command(text, reply) => self.command(text, Some(reply)).await,
        }
    }

    async fn overlay_event(&mut self, event: OverlayEvent) {
        match event {
            OverlayEvent::StopClicked => {
                let _ = self.interrupt(Terminated).await;
            }
            OverlayEvent::BeginEdit => {
                let _ = self.begin_edit().await;
            }
            OverlayEvent::CancelEdit => {
                if self.status.state == Editing {
                    let _ = if self.hands_free() {
                        self.resume().await
                    } else {
                        self.interrupt(Paused).await
                    };
                }
            }
            OverlayEvent::ResumeClicked => {
                if matches!(self.status.state, Paused | Editing) {
                    let _ = self.resume().await;
                }
            }
            OverlayEvent::ConfirmClicked(id) => {
                self.confirm_review(id, Destination::default()).await
            }
            OverlayEvent::CancelClicked(id) => {
                let _ = self.cancel_review(id).await;
            }
            OverlayEvent::SubmitCommand(text) => {
                if self.status.state == Editing {
                    self.command(text, None).await;
                }
            }
        }
    }

    async fn input(&mut self, event: InputEvent) {
        if event.source == InputSource::Synthetic {
            return;
        }
        // Physical events can queue while a local speech interruption drains.
        let running = (self.status.state == Running && !self.only_speaking())
            || (self.status.state == Listening
                && self.takeover_until.is_some_and(|until| event.at <= until));
        // Whoever speaks still has a hand on the mouse, and other things to do
        // until something happens. That is in the way of an action only.
        let hands_free = self.hands_free();
        let thinking = hands_free && self.active_command.is_none();
        let running = running && !(thinking && self.untouched.is_some());
        let takeover = match event.kind {
            InputKind::Key { key, pressed: true }
                if key.eq_ignore_ascii_case("Escape") || key.eq_ignore_ascii_case("Esc") =>
            {
                if self
                    .last_escape
                    .replace(event.at)
                    .and_then(|last| event.at.checked_duration_since(last))
                    .is_some_and(|gap| gap <= self.config.double_escape_window)
                {
                    self.last_escape = None;
                    let _ = self.interrupt(Terminated).await;
                    return;
                }
                self.status.state == Reviewing
            }
            InputKind::Key { pressed, .. } => pressed,
            // While reviewing, the user owns the pointer and must reach the Pill.
            InputKind::Motion { dx, dy } => {
                running && !thinking && dx.hypot(dy) > self.config.deadband_px
            }
            InputKind::Button {
                pressed,
                on_overlay,
                ..
            } => pressed && !on_overlay,
            InputKind::Scroll { delta } => delta != 0,
        };
        if takeover && (running || self.status.state == Reviewing) {
            if hands_free {
                self.report_error(crate::ui_copy::TAKEN_OVER);
            }
            let _ = self.stand_down().await;
        }
    }

    /// Commands come by voice, through a transcriber.
    fn hands_free(&self) -> bool {
        let models = &self.models.capabilities;
        self.audio.is_some() && models.speech_input && !models.brain_audio_input
    }

    /// Drop the work in hand. A session that is typed to then waits for its
    /// user to resume. One that is spoken to keeps listening: nobody says
    /// "resume" to something that does not hear.
    async fn stand_down(&mut self) -> Result<(), ControlError> {
        if self.hands_free() {
            self.interrupt_speech().await
        } else {
            self.interrupt(Paused).await
        }
    }

    async fn begin_edit(&mut self) -> Result<(), ControlError> {
        if self.status.state == Terminated {
            return Err(ControlError::Blocked(Terminated));
        }
        self.interrupt(Editing).await
    }

    async fn resume(&mut self) -> Result<(), ControlError> {
        if self.status.state == Reviewing {
            return Err(ControlError::Blocked(Reviewing));
        }
        if matches!(self.status.state, Terminated | Paused | Editing) {
            self.last_escape = None;
            self.status.state = Ready;
            self.listen();
            self.present().await?;
        }
        Ok(())
    }

    fn retire_generation(&mut self) {
        self.partial(String::new());
        self.repeats.reset();
        self.active_command = None;
        self.hud_command = None;
        self.review_observation = None;
        self.instant_turn = false;
        self.audio_queue.clear();
        self.takeover_until = None;
        self.token.cancel();
        self.dialogue = None;
        self.speech = None;
        self.playback = None;
        self.token = CancellationToken::new();
        self.status.generation_id += 1;
    }

    fn report_error(&self, error: impl std::fmt::Display) {
        let _ = self.events.send(SessionEvent::Error(error.to_string()));
    }

    async fn pause_with_error(&mut self, error: impl std::fmt::Display) {
        self.report_error(error);
        let _ = self.stand_down().await;
    }

    async fn interrupt(&mut self, state: SessionState) -> Result<(), ControlError> {
        let leaving_running = self.status.state == Running && state == Listening;
        self.overlay.invalidate_feedback(self.status.generation_id);
        self.retire_generation();
        self.status.scene_revision += 1;
        self.status.state = state;
        self.status.review_id = None;
        self.pending = None;
        self.status.observation_id = None;
        self.last = None;
        self.shapes.clear();
        // Poll cancellation while releasing. An in-flight apply may still hold
        // the backend lock that release_all_inputs needs. A hidden HUD also
        // needs its paired restore before we present the new state.
        let job = self.job.take();
        let (drained, released, flushed) = tokio::join!(
            async move {
                match job {
                    Some(job) => Some(job.await.1),
                    None => None,
                }
            },
            self.desktop.release_all_inputs(),
            async {
                if let Some(audio) = &self.audio {
                    audio.flush_playback().await?;
                }
                Ok::<_, AudioError>(())
            }
        );
        if let Some(completion) = drained {
            let interrupted = if blocked(state) {
                ControlError::Blocked(state)
            } else {
                ModelError::Cancelled.into()
            };
            match completion {
                Completion::Proposed(reply, _)
                | Completion::Rechecked(reply, _)
                | Completion::Submitted(reply, _)
                | Completion::Annotated(reply, _, _) => {
                    self.respond(reply, Err(interrupted));
                }
                Completion::Prompt(reply, _) => {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(interrupted));
                    }
                }
                Completion::Observed(reply, _) => {
                    let _ = reply.send(Err(interrupted));
                }
            }
        }
        if let Err(error) = &released {
            self.report_error(error);
        }
        if let Err(error) = &flushed {
            self.report_error(error);
        }
        if (released.is_err() || flushed.is_err()) && state != Terminated {
            self.status.state = Paused;
        }
        // A replacement command draws Running in its cancellable capture job.
        if self.status.state != Running {
            self.present()
                .await
                .inspect_err(|error| self.report_error(error))?;
        }
        if leaving_running {
            self.takeover_until = Some(Instant::now());
        }
        released?;
        flushed?;
        Ok(())
    }

    pub(super) fn present(&self) -> BoxFuture<'_, Result<(), OverlayError>> {
        self.overlay.present_hud(self.scene(), self.hud_context())
    }

    fn hud_context(&self) -> HudContext {
        HudContext {
            generation_id: self.status.generation_id,
            command: self.hud_command.clone(),
            review_target: None,
        }
    }

    fn scene(&self) -> Scene {
        let pill = match self.status.state {
            Ready => PillState::Ready,
            Listening => PillState::Listening,
            Running => PillState::Running,
            Paused => PillState::Paused,
            Editing => PillState::Editing,
            Reviewing => PillState::Reviewing(self.pending.as_ref().unwrap().prompt.clone()),
            Terminated => PillState::Terminated,
        };
        // The reference rectangle is only used by canvas shapes after a capture.
        let bounds = self.last.as_ref().map(|o| o.bounds).unwrap_or(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        });
        Scene {
            revision: self.status.scene_revision,
            bounds,
            shapes: self.shapes.clone(),
            pill,
        }
    }

    async fn complete(&mut self, completion: Completion) {
        match completion {
            Completion::Prompt(reply, result) => {
                if let (Ok(BrainInput::Text(text)), Some(seen)) = (&result, &self.last) {
                    let caps = self.desktop.capabilities();
                    let active = seen.active_window.as_ref();
                    let fills_screen = active
                        .and_then(|window| window.bounds)
                        .map(|window| seen.monitors.iter().any(|m| m.bounds == window));
                    if caps.capture
                        && caps.input_injection
                        && let Some(update) = instant::parse_browser(text, active, fills_screen)
                    {
                        self.submit_instant(update, reply).await;
                        return;
                    }
                }
                if let Err(error) = &result {
                    self.pause_with_error(error).await;
                }
                let result = result.map(|input| self.open_brain(input));
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            Completion::Proposed(reply, result) => {
                if let Err(error) = &result {
                    self.pause_with_error(error).await;
                }
                self.respond(
                    reply,
                    result.map(|()| self.nack("Awaiting confirmation on the desktop")),
                );
            }
            Completion::Rechecked(reply, result) => {
                if let Err(error) = &result {
                    self.report_error(error);
                }
                self.rechecked(reply, result).await;
            }
            Completion::Submitted(reply, result) => {
                if result.is_err() {
                    let _ = self.desktop.release_all_inputs().await;
                }
                let result = match result {
                    Err(ControlError::Desktop(DesktopError::StaleObservation(_))) => {
                        Ok(self.nack("Stale observation"))
                    }
                    result => result,
                };
                self.respond(reply, result);
            }
            Completion::Observed(reply, result) => {
                let _ = reply.send(result);
            }
            Completion::Annotated(reply, result, receipt) => {
                let result = result.map(|shapes| {
                    self.shapes = shapes;
                    self.status.scene_revision += 1;
                    receipt.unwrap_or_else(|| self.ack())
                });
                self.respond(reply, result);
            }
        }
    }

    fn context(&self, cancellation_token: CancellationToken) -> Ctx {
        Ctx {
            session_id: self.status.session_id.clone(),
            generation_id: self.status.generation_id,
            deadline: Instant::now() + self.config.model_timeout,
            cancellation_token,
        }
    }

    fn work(&self) -> Work {
        Work {
            ctx: self.context(self.token.child_token()),
            verify: self.models.verify.clone(),
            motor: self.models.motor.clone(),
            continuous: self.models.capabilities.continuous_motor,
            marker: None,
            desktop: self.desktop.clone(),
            overlay: self.overlay.clone(),
            capture_request: self.capture_request.clone(),
            last: self.last.clone(),
        }
    }

    fn ack(&self) -> ResultMsg {
        let now = Instant::now();
        work::executed(
            Receipt {
                observation_id: self.status.observation_id.unwrap_or_default(),
                started_at: now,
                completed_at: now,
            },
            None,
        )
    }

    fn nack(&self, reason: &str) -> ResultMsg {
        ResultMsg::Nack {
            reason: reason.into(),
            current_generation: self.status.generation_id,
            current_revision: self.status.scene_revision,
        }
    }

    fn reject(
        &self,
        envelope: &Envelope,
        update: &Update,
    ) -> Option<Result<ResultMsg, ControlError>> {
        let status = &self.status;
        if envelope.session_id != status.session_id
            || envelope.generation_id != status.generation_id
        {
            return Some(Ok(self.nack("Stale session or generation")));
        }
        if envelope.scene_revision != status.scene_revision
            || matches!(update, Update::SceneDelta { base_revision, .. } if *base_revision != status.scene_revision)
        {
            return Some(Ok(self.nack("Stale scene revision")));
        }
        // Confirmation captures a fresh frame. The tool can still be cancelled
        // against its original frame, but no other action gets this exception.
        let cancels_reviewed = matches!(update, Update::Cancelled(_))
            && self.active_command.as_ref() == Some(&envelope.command_id)
            && envelope.observation_id == self.review_observation;
        if envelope.observation_id.is_some()
            && envelope.observation_id != status.observation_id
            && !cancels_reviewed
        {
            return Some(Ok(self.nack("Stale observation")));
        }
        if blocked(status.state) && !matches!(update, Update::Ready(Action::Stop)) {
            return Some(Err(ControlError::Blocked(status.state)));
        }
        None
    }

    fn input_error(&self, update: &Update) -> Option<ControlError> {
        (!self.desktop.capabilities().input_injection && gate::acts_on_desktop(update)).then(|| {
            DesktopError::Unavailable(
                "Input control is not available on this desktop. It can be observed only".into(),
            )
            .into()
        })
    }

    async fn submit(&mut self, envelope: Envelope, update: Update, reply: Destination) {
        if let Some(rejected) = self.reject(&envelope, &update) {
            self.respond(reply, rejected);
            return;
        }
        if !self.desktop.capabilities().capture
            && !matches!(update, Update::Ready(Action::Stop) | Update::Cancelled(_))
        {
            self.respond(
                reply,
                Err(DesktopError::Unavailable("No display connected".into()).into()),
            );
            return;
        }
        // A capture-only desktop can be watched but not driven. This runs before
        // anything is proposed for review or handed to a motor or the launcher,
        // so no route to the desktop is left open, semantic actions included.
        if let Some(error) = self.input_error(&update) {
            self.respond(reply, Err(error));
            return;
        }
        self.status.next_seq += 1;
        if matches!(update, Update::Ready(Action::Stop) | Update::Cancelled(_)) {
            let result = if matches!(update, Update::Cancelled(_)) {
                self.stand_down().await
            } else {
                self.interrupt(Terminated).await
            };
            let result = result.map(|_| self.ack());
            self.respond(reply, result);
            return;
        }
        let (update, held) = match self.aim(update).await {
            Ok(aimed) => aimed,
            Err(reason) => {
                self.respond(reply, Ok(ResultMsg::Failed(reason)));
                return;
            }
        };
        let review_id = self.status.next_seq - 1;
        // Reading a question and saying the answer takes longer than a click.
        let patience = self.config.review_timeout * if self.hands_free() { 2 } else { 1 };
        let mut gate = gate::classify(&update, review_id, patience);
        if held.is_some() && gate == Gate::Allow {
            gate = Gate::Review {
                review_id,
                deadline: Instant::now() + patience,
            };
        }
        if let Gate::Block(reason) = gate {
            self.respond(reply, Ok(ResultMsg::Failed(reason)));
            return;
        }
        if reply.command_id.is_some()
            && gate::acts_on_desktop(&update)
            && self.repeats.blocks(&update)
        {
            self.respond(
                reply,
                Ok(self.nack(
                    "Repeated identical desktop action blocked. Inspect the screen or try a different approach.",
                )),
            );
            return;
        }
        if let Gate::Review {
            deadline,
            review_id,
        } = gate
        {
            let summary = match &held {
                Some(what) => gate::held_summary(&update, what),
                None => gate::summary(&update),
            };
            self.propose(update, held, summary, reply, review_id, deadline);
            return;
        }
        self.execute(update, reply);
    }

    fn execute(&mut self, update: Update, reply: Destination) {
        let entering = self.status.state != Running;
        self.status.state = Running;
        if let Some(changes) = canvas::changes(&update) {
            self.annotate(reply, changes, None);
            return;
        }
        let mut work = self.work();
        let instant = self.instant_turn;
        if instant || gate::acts_on_desktop(&update) {
            self.untouched = None;
        }
        let presentation = (entering || instant).then(|| (self.scene(), self.hud_context()));
        let cues = self.feedback();
        let fragment = matches!(update, Update::Begin(_) | Update::Delta(_));
        let ack = self.ack();
        self.active_command = reply.command_id.clone();
        self.job = Some(Box::pin(async move {
            let result = async {
                if let Some((scene, context)) = presentation {
                    work.wait(work.overlay.present_hud(scene, context)).await?;
                }
                if fragment {
                    return Ok(ack);
                }
                ActionFeedback::attach(&mut work, cues.clone());
                if instant {
                    let result = instant::execute(&mut work, update).await?;
                    // The foreground and scroll position may have changed.
                    work.last = None;
                    return Ok(result);
                }
                let feedback = reply.command_id.is_some()
                    && !matches!(update, Update::Ready(Action::Inspect { .. }));
                let result = work.execute(update).await?;
                // Verification already supplies the post-action observation.
                // Never label the pre-action frame as the Brain's next view.
                if feedback
                    && matches!(result, ResultMsg::Executed { .. })
                    && let Err(failure) = work.after().await
                {
                    return Ok(failure);
                }
                Ok(result)
            }
            .await;
            if !fragment {
                cues.send(HudCueKind::ActionFinished);
            }
            (work, Completion::Submitted(reply, result))
        }));
    }

    fn annotate(
        &mut self,
        reply: Destination,
        changes: Vec<OverlayShape>,
        receipt: Option<ResultMsg>,
    ) {
        if !changes.iter().all(canvas::valid) {
            self.respond(
                reply,
                Err(ControlError::InvalidRequest("Invalid canvas shape".into())),
            );
            return;
        }
        let mut scene = self.scene();
        let context = self.hud_context();
        scene.revision += 1;
        if changes.is_empty() {
            scene.shapes.clear();
        }
        scene.shapes.extend(changes);
        let mut work = self.work();
        self.active_command = reply.command_id.clone();
        self.job = Some(Box::pin(async move {
            let result = async {
                if !scene.shapes.is_empty() {
                    scene.bounds = work.before().await?.bounds;
                }
                work.wait(work.overlay.present_hud(scene.clone(), context))
                    .await?;
                Ok(scene.shapes)
            }
            .await;
            (work, Completion::Annotated(reply, result, receipt))
        }));
    }
}
