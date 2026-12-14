//! Фізичний рушій плавних UI-анімацій EXMLauncher (#15):
//! - Демпфовані пружини (`SpringValue`) для природних переходів розділів, модалок, тостів і «Ритуалу запуску»;
//! - Функції плавності (`ease_out_expo`, `ease_out_cubic`) без сторонніх крейтів і з 0% CPU у стані спокою.

/// Демпфована 1D-пружина (Hooke's law + viscous damping).
#[derive(Debug, Clone, Copy)]
pub struct SpringValue {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl SpringValue {
    /// Пружний, але чіткий відгук без зайвого «желе» (для переходів розділів та модалок).
    pub fn snappy(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 260.0,
            damping: 26.0,
        }
    }

    /// М'яка атмосферна пружина (для аури «Ритуалу запуску» та підсвічування).
    pub fn gentle(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 110.0,
            damping: 18.0,
        }
    }

    /// Миттєво скидає позицію й запускає рух до `target` (ігнорується в `low_spec_mode`).
    pub fn kick(&mut self, from: f32, to: f32, instant: bool) {
        if instant {
            self.value = to;
            self.target = to;
            self.velocity = 0.0;
        } else {
            self.value = from;
            self.target = to;
            self.velocity = 0.0;
        }
    }

    pub fn set_target(&mut self, to: f32, instant: bool) {
        self.target = to;
        if instant {
            self.value = to;
            self.velocity = 0.0;
        }
    }

    /// Крок інтегрування фізики з захистом від великих `dt`. Повертає `true`, якщо пружина ще рухається.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.001, 0.05);
        let disp = self.value - self.target;
        let force = -self.stiffness * disp - self.damping * self.velocity;
        self.velocity += force * dt;
        self.value += self.velocity * dt;

        if (self.value - self.target).abs() < 0.002 && self.velocity.abs() < 0.004 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_moving(&self) -> bool {
        (self.value - self.target).abs() >= 0.002 || self.velocity.abs() >= 0.004
    }
}

/// Експоненціальне затухання (швидкий старт, шовкова зупинка — для появи тостів і карток).
pub fn ease_out_expo(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2.0f32.powf(-10.0 * t)
    }
}
