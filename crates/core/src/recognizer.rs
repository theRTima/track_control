use crate::types::{Side, SwipeEvent, TouchPoint};

#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub start_zone: f32,
    pub edge_hug: f32,
    pub drift_limit: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            start_zone: 0.12,
            edge_hug: 0.05,
            drift_limit: 0.15,
        }
    }
}

#[derive(Debug, Default)]
pub struct Recognizer {
    tuning: Tuning,
    active_side: Option<Side>,
    last_along: f32,
    anchor_perpendicular: f32,
    waiting_for_release: bool,
}

impl Recognizer {
    pub fn new(tuning: Tuning) -> Self {
        Self {
            tuning,
            ..Default::default()
        }
    }

    pub fn set_edge_zone(&mut self, zone: f32) {
        self.tuning.start_zone = zone;
        self.tuning.edge_hug = zone / 2.0;
    }

    pub fn reset(&mut self) {
        self.active_side = None;
        self.last_along = 0.0;
        self.anchor_perpendicular = 0.0;
        self.waiting_for_release = false;
    }

    pub fn is_active(&self) -> bool {
        self.active_side.is_some()
    }

    pub fn process(&mut self, fingers: &[TouchPoint]) -> Vec<SwipeEvent> {
        let mut events = Vec::with_capacity(1);
        self.process_into(fingers, &mut events);
        events
    }

    pub fn process_into(&mut self, fingers: &[TouchPoint], events: &mut Vec<SwipeEvent>) {
        if fingers.is_empty() {
            self.waiting_for_release = false;
            self.finish_into(events);
            return;
        }
        if self.waiting_for_release {
            return;
        }
        if fingers.len() != 2 {
            if self.active_side.is_some() {
                self.cancel_into(events);
            }
            return;
        }

        let (first, second) = (fingers[0], fingers[1]);

        if let Some(side) = self.active_side {
            let along = (self.along(side, first) + self.along(side, second)) / 2.0;
            let perpendicular =
                (self.perpendicular(side, first) + self.perpendicular(side, second)) / 2.0;

            if (perpendicular - self.anchor_perpendicular).abs() > self.tuning.drift_limit {
                self.cancel_into(events);
                return;
            }

            let delta = along - self.last_along;
            self.last_along = along;
            if delta != 0.0 {
                events.push(SwipeEvent::Changed(side, delta));
            }
            return;
        }

        let Some(side) = self.common_edge(first, second) else {
            return;
        };
        self.active_side = Some(side);
        self.last_along = self.along(side, first) / 2.0 + self.along(side, second) / 2.0;
        self.anchor_perpendicular =
            self.perpendicular(side, first) / 2.0 + self.perpendicular(side, second) / 2.0;
        events.push(SwipeEvent::Began(side));
    }

    fn finish_into(&mut self, events: &mut Vec<SwipeEvent>) {
        if let Some(side) = self.active_side.take() {
            self.waiting_for_release = true;
            events.push(SwipeEvent::Ended(side));
        }
    }

    fn cancel_into(&mut self, events: &mut Vec<SwipeEvent>) {
        if self.active_side.take().is_none() {
            return;
        }
        self.waiting_for_release = true;
        events.push(SwipeEvent::Cancelled);
    }

    fn common_edge(&self, first: TouchPoint, second: TouchPoint) -> Option<Side> {
        let a = self.nearest_edge(first)?;
        let b = self.nearest_edge(second)?;
        if a.0 != b.0 || a.1.min(b.1) > self.tuning.edge_hug {
            return None;
        }
        Some(a.0)
    }

    fn nearest_edge(&self, point: TouchPoint) -> Option<(Side, f32)> {
        let candidates = [
            (Side::Left, point.x),
            (Side::Right, 1.0 - point.x),
            (Side::Bottom, point.y),
            (Side::Top, 1.0 - point.y),
        ];
        let mut best: Option<(Side, f32)> = None;
        for (side, distance) in candidates {
            if !(0.0..=self.tuning.start_zone).contains(&distance) {
                continue;
            }
            if best.map(|(_, d)| distance < d).unwrap_or(true) {
                best = Some((side, distance));
            }
        }
        best
    }

    fn along(&self, side: Side, point: TouchPoint) -> f32 {
        match side {
            Side::Left | Side::Right => point.y,
            Side::Top | Side::Bottom => point.x,
        }
    }

    fn perpendicular(&self, side: Side, point: TouchPoint) -> f32 {
        match side {
            Side::Left => point.x,
            Side::Right => 1.0 - point.x,
            Side::Bottom => point.y,
            Side::Top => 1.0 - point.y,
        }
    }
}
