//! Turning a camera from the page.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use config::Turning;
use onvif::{Device, MOVES_FOR, Movable, Speed};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::own_events::REFUSED_WAIT;
use crate::settings::Refusal;
use crate::{Shared, check_camera};

const LONGEST_NAME: usize = 60;

/// Cameras that were turned, so that not every step begins with questions.
#[derive(Default)]
pub struct Turners(Mutex<HashMap<String, Arc<Turner>>>);

struct Turner {
    place: Turning,
    /// One order after another, or a stop could overtake the move before it.
    orders: tokio::sync::Mutex<Known>,
    /// Counts orders as they arrive, to know whether another one came.
    newest: AtomicU64,
}

#[derive(Default)]
struct Known {
    camera: Option<Arc<Movable>>,
    /// The camera did not let us in, and is left alone for some time.
    refused: Option<(Instant, String)>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    /// Has to be repeated within two seconds, or the camera stops. So it does
    /// if the page is closed or the connection breaks.
    Move {
        #[serde(default)]
        pan: f32,
        #[serde(default)]
        tilt: f32,
        #[serde(default)]
        zoom: f32,
    },
    Stop,
    Preset(String),
    Save(String),
}

fn failed(problem: impl Into<String>) -> Refusal {
    Refusal(StatusCode::BAD_GATEWAY, vec![problem.into()])
}

impl Turners {
    fn of(&self, app: &Shared, name: &str) -> Result<Arc<Turner>, Refusal> {
        let cameras = app.cameras();
        let camera = cameras.iter().find(|c| c.name == name);
        let place = camera.and_then(|c| c.turning.clone());
        let gone = || Refusal(StatusCode::NOT_FOUND, vec!["it cannot be turned".into()]);
        let place = place.ok_or_else(gone)?;
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turner) = known.get(name).filter(|t| t.place == place) {
            return Ok(turner.clone());
        }
        let turner = Arc::new(Turner {
            place,
            orders: tokio::sync::Mutex::default(),
            newest: AtomicU64::new(0),
        });
        known.insert(name.to_owned(), turner.clone());
        Ok(turner)
    }
}

impl Turner {
    async fn run<T: Send + 'static>(
        &self,
        state: &mut Known,
        order: impl FnOnce(&Movable) -> Result<T, String> + Send + 'static,
    ) -> Result<T, Refusal> {
        if let Some((when, problem)) = &state.refused
            && when.elapsed() < REFUSED_WAIT
        {
            return Err(failed(problem.clone()));
        }
        let (known, place) = (state.camera.clone(), self.place.clone());
        let was_in = known.is_some();
        let run = move || {
            let camera = match known {
                Some(camera) => camera,
                None => {
                    let device = Device::open(&place.host, place.port, &place.credentials)?;
                    Arc::new(device.movable()?)
                }
            };
            Ok((order(&camera)?, camera))
        };
        let done: Result<_, String> = tokio::task::spawn_blocking(run)
            .await
            .unwrap_or_else(|_| Err("internal error".into()));
        // After a failure everything is asked again: it may have been replaced.
        state.camera = done.as_ref().ok().map(|(_, camera)| camera.clone());
        // Whoever was let in before is asked again: the clock of the camera may have been set.
        let problem = done.as_ref().err().filter(|p| onvif::is_refusal(p));
        let problem = problem.filter(|_| !was_in);
        state.refused = problem.map(|p| {
            let text = format!(
                "{p}; so that it does not lock this computer out, it is asked again in an \
                 hour, or when its settings change"
            );
            (Instant::now(), text)
        });
        done.map(|(answer, _)| answer).map_err(failed)
    }
}

/// The places that the camera remembers.
pub async fn presets(
    State(app): State<Shared>,
    Path(camera): Path<String>,
) -> Result<Json<Value>, Refusal> {
    check_camera(&camera).map_err(|_| failed("there is no such camera"))?;
    let turner = app.turners.of(&app, &camera)?;
    let mut state = turner.orders.lock().await;
    let presets = turner.run(&mut state, Movable::presets).await?;
    let presets: Vec<_> = presets
        .into_iter()
        .map(|p| json!({ "token": p.token, "name": p.name }))
        .collect();
    Ok(Json(json!({ "presets": presets })))
}

pub async fn order(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Json(order): Json<Order>,
) -> Result<StatusCode, Refusal> {
    check_camera(&camera).map_err(|_| failed("there is no such camera"))?;
    let turner = app.turners.of(&app, &camera)?;
    let count = turner.newest.fetch_add(1, Ordering::Relaxed) + 1;
    let mut state = turner.orders.lock().await;
    match order {
        // While it waited for a slow camera, something newer was wanted.
        Order::Move { .. } if turner.newest.load(Ordering::Relaxed) != count => {}
        Order::Move { pan, tilt, zoom } => {
            let speed = Speed { pan, tilt, zoom };
            // Some cameras do not stop by themselves, whatever they are told.
            let later = turner.clone();
            tokio::spawn(async move {
                tokio::time::sleep(MOVES_FOR).await;
                let mut state = later.orders.lock().await;
                if later.newest.load(Ordering::Relaxed) == count {
                    let _ = later.run(&mut state, Movable::stop).await;
                }
            });
            turner.run(&mut state, move |c| c.go(speed)).await?;
        }
        Order::Stop => turner.run(&mut state, Movable::stop).await?,
        Order::Preset(token) => turner.run(&mut state, move |c| c.go_to(&token)).await?,
        Order::Save(name) => {
            let name = name.trim().to_owned();
            if name.is_empty() || name.chars().count() > LONGEST_NAME {
                return Err(Refusal(
                    StatusCode::BAD_REQUEST,
                    vec!["give the position a short name".into()],
                ));
            }
            turner.run(&mut state, move |c| c.remember(&name)).await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
