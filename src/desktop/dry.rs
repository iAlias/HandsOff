//! A desktop that reports what would happen and sends nothing.
use std::sync::{Arc, Mutex};

use futures::{future::BoxFuture, stream::BoxStream};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{accessibility::Element, *};

pub struct DryRun {
    inner: Arc<dyn DesktopBackend>,
    screen: Mutex<Option<Rect>>,
}

impl DryRun {
    pub fn new(inner: Arc<dyn DesktopBackend>) -> Self {
        Self {
            inner,
            screen: Mutex::new(None),
        }
    }

    /// "(801, 504) on button “Salva”"
    async fn at(&self, point: NormPoint) -> String {
        let screen = *self.screen.lock().unwrap();
        let Some((x, y)) = screen.and_then(|s| point.to_pixel(s).ok()) else {
            return format!("({:.3}, {:.3}) of the screen", point.x, point.y);
        };
        match self.inner.control(Some((x, y))).await {
            Some(e) => format!(
                "({x}, {y}) on {} “{}”",
                format!("{:?}", e.role).to_lowercase(),
                e.name
            ),
            None => format!("({x}, {y})"),
        }
    }

    async fn describe(&self, primitive: &Primitive) -> Option<String> {
        Some(match primitive {
            // Pointer travel is noise: the click or drag that follows says where.
            Primitive::Move { .. } => return None,
            Primitive::Click {
                point,
                button,
                count,
            } => format!("{button:?} click x{count} at {}", self.at(*point).await),
            Primitive::Drag { from, to, .. } => format!(
                "drag from {} to {}",
                self.at(*from).await,
                self.at(*to).await
            ),
            Primitive::Scroll { target, delta } => {
                format!("scroll {delta} at {}", self.at(*target).await)
            }
            Primitive::Press { button } => format!("press the {button:?} button"),
            Primitive::Release { button } => format!("release the {button:?} button"),
            Primitive::Key { chord } => format!("press {}", chord.join("+")),
            // Typed text may be private: its length is enough.
            Primitive::Text(text) => format!("type {} characters", text.chars().count()),
        })
    }
}

impl DesktopBackend for DryRun {
    fn observe(&self, request: CaptureRequest) -> BoxFuture<'_, Result<Observation, DesktopError>> {
        Box::pin(async move {
            let observation = self.inner.observe(request).await?;
            *self.screen.lock().unwrap() = Some(observation.bounds);
            Ok(observation)
        })
    }

    fn apply(
        &self,
        observation_id: u64,
        primitive: Primitive,
        token: CancellationToken,
    ) -> BoxFuture<'_, Result<Receipt, DesktopError>> {
        Box::pin(async move {
            if token.is_cancelled() {
                return Err(DesktopError::Cancelled);
            }
            let started_at = Instant::now();
            if let Some(line) = self.describe(&primitive).await {
                eprintln!("dry run: {line}");
            }
            Ok(Receipt {
                observation_id,
                started_at,
                completed_at: Instant::now(),
            })
        })
    }

    fn events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>> {
        self.inner.events()
    }

    fn release_all_inputs(&self) -> BoxFuture<'_, Result<(), DesktopError>> {
        self.inner.release_all_inputs()
    }

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn capture_backend(&self) -> Option<&'static str> {
        self.inner.capture_backend()
    }

    fn controls(&self) -> BoxFuture<'_, Vec<Element>> {
        self.inner.controls()
    }

    fn find(&self, query: &str) -> BoxFuture<'_, Vec<Element>> {
        let query = query.to_owned();
        Box::pin(async move { self.inner.find(&query).await })
    }

    fn control(&self, at: Option<(i32, i32)>) -> BoxFuture<'_, Option<Element>> {
        self.inner.control(at)
    }

    fn dry_run(&self) -> bool {
        true
    }
}
