#[derive(Debug, Clone)]
pub struct SpringValue {
    pub value: f64,
    pub velocity: f64,
    pub target: f64,
    pub stiffness: f64,
    pub damping: f64,
}

impl SpringValue {
    pub fn new(initial: f64, stiffness: f64, damping: f64) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn snap(&mut self, v: f64) {
        self.value = v;
        self.target = v;
        self.velocity = 0.0;
    }

    pub fn impulse(&mut self, dv: f64) {
        self.velocity += dv;
    }

    pub fn step(&mut self, dt: f64) {
        if dt <= 0.0 {
            return;
        }
        let clamped = dt.min(0.04);
        let steps = if clamped > 0.012 { 2 } else { 1 };
        let h = clamped / steps as f64;
        for _ in 0..steps {
            let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
            self.velocity += force * h;
            self.value += self.velocity * h;
        }
    }

    pub fn is_settled(&self, value_eps: f64, vel_eps: f64) -> bool {
        (self.value - self.target).abs() <= value_eps && self.velocity.abs() <= vel_eps
    }
}
