//! PH2 fixed translational coordinates: diagonal mass, grounded springs/dampers,
//! symmetric pair links. Uncoupled coordinates form a diagonal modal bank.
//! Offline reference solver; no graph/constraint or measured-body claim.
use crate::PhysicsError;
use crate::diagnostics::StepReport;
use crate::oscillator::OperatingEnvelope;
use crate::units::*;

const MAX_COORDINATES: usize = 32;

#[derive(Debug, Clone, Copy)]
pub struct Coordinate {
    pub mass: Kilograms,
    pub stiffness: NewtonsPerMeter,
    pub damping: NewtonSecondsPerMeter,
}

impl Coordinate {
    /// A diagonal mode with peak-normalized displacement and effective mass.
    /// Damping ratio is dimensionless; frequency is the undamped natural Hz.
    pub fn mode(mass: Kilograms, hz: Hertz, ratio: f64) -> Result<Self, PhysicsError> {
        if !ratio.is_finite() || ratio < 0.0 || hz.get() <= 0.0 || mass.get() <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        let w = std::f64::consts::TAU * hz.get();
        Ok(Self {
            mass,
            stiffness: NewtonsPerMeter::new(mass.get() * w * w)?,
            damping: NewtonSecondsPerMeter::new(2.0 * mass.get() * w * ratio)?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub stiffness: NewtonsPerMeter,
    pub damping: NewtonSecondsPerMeter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State<const N: usize> {
    pub displacement: [Meters; N],
    pub velocity: [MetersPerSecond; N],
}

/// Re/Im of velocity / force (m/s/N), convention exp(+i omega t).
#[derive(Debug, Clone, Copy)]
pub struct Admittance {
    pub re: f64,
    pub im: f64,
}

#[derive(Debug, Clone)]
pub struct Model<const N: usize> {
    mass: [f64; N],
    stiffness: [[f64; N]; N],
    damping: [[f64; N]; N],
    factor: [[f64; N]; N],
    ground_k: [f64; N],
    ground_c: [f64; N],
    envelope: OperatingEnvelope,
    dt: f64,
}

fn dot<const N: usize>(a: &[f64; N], b: &[f64; N]) -> f64 {
    (0..N).map(|i| a[i] * b[i]).sum()
}

fn multiply<const N: usize>(a: &[[f64; N]; N], x: &[f64; N]) -> [f64; N] {
    std::array::from_fn(|i| dot(&a[i], x))
}

// Evaluate the nonnegative quadratic form from the grounded topology rather
// than subtracting large nearly equal matrix terms at a common-mode state.
fn quadratic<const N: usize>(a: &[[f64; N]; N], ground: &[f64; N], x: &[f64; N]) -> f64 {
    let mut value = (0..N).map(|i| ground[i] * x[i] * x[i]).sum::<f64>();
    for i in 0..N {
        for j in i + 1..N {
            let difference = x[i] - x[j];
            value += -a[i][j] * difference * difference;
        }
    }
    value
}

fn factor<const N: usize>(a: [[f64; N]; N]) -> Result<[[f64; N]; N], PhysicsError> {
    let mut l = [[0.0; N]; N];
    for i in 0..N {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            let value = a[i][j] - sum;
            if i == j {
                if value <= 0.0 || !value.is_finite() {
                    return Err(PhysicsError::NumericalFailure);
                }
                l[i][j] = value.sqrt();
            } else {
                l[i][j] = value / l[j][j];
            }
            if !l[i][j].is_finite() {
                return Err(PhysicsError::NumericalFailure);
            }
        }
    }
    Ok(l)
}

fn solve<const N: usize>(l: &[[f64; N]; N], rhs: [f64; N]) -> [f64; N] {
    let mut x = rhs;
    for i in 0..N {
        let sum: f64 = (0..i).map(|j| l[i][j] * x[j]).sum();
        x[i] = (x[i] - sum) / l[i][i];
    }
    for i in (0..N).rev() {
        let sum: f64 = (i + 1..N).map(|j| l[j][i] * x[j]).sum();
        x[i] = (x[i] - sum) / l[i][i];
    }
    x
}

fn add_link<const N: usize>(matrix: &mut [[f64; N]; N], a: usize, b: usize, value: f64) {
    matrix[a][a] += value;
    matrix[b][b] += value;
    matrix[a][b] -= value;
    matrix[b][a] -= value;
}

fn bound<const N: usize>(a: &[[f64; N]; N], mass: &[f64; N]) -> f64 {
    // Infinity norm of M^-1 A bounds eigenvalues of the similar symmetric matrix.
    (0..N)
        .map(|i| a[i].iter().map(|x| x.abs()).sum::<f64>() / mass[i])
        .fold(0.0, f64::max)
}

impl<const N: usize> Model<N> {
    pub fn prepare(
        coordinates: [Coordinate; N],
        links: &[Link],
        envelope: OperatingEnvelope,
        dt: Seconds,
    ) -> Result<Self, PhysicsError> {
        let dt = dt.get();
        if N == 0 || N > MAX_COORDINATES || dt <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        if envelope.max_displacement.get() <= 0.0
            || envelope.max_velocity.get() <= 0.0
            || envelope.max_force.get() <= 0.0
        {
            return Err(PhysicsError::InvalidParameter);
        }
        let mass = coordinates.map(|c| c.mass.get());
        let mut stiffness = [[0.0; N]; N];
        let mut damping = [[0.0; N]; N];
        for (i, c) in coordinates.iter().enumerate() {
            if mass[i] <= 0.0 || c.stiffness.get() <= 0.0 || c.damping.get() < 0.0 {
                return Err(PhysicsError::InvalidParameter);
            }
            stiffness[i][i] = c.stiffness.get();
            damping[i][i] = c.damping.get();
        }
        for link in links {
            let (a, b) = (link.a, link.b);
            let (k, c) = (link.stiffness.get(), link.damping.get());
            if a >= N || b >= N || a == b || k < 0.0 || c < 0.0 {
                return Err(PhysicsError::InvalidParameter);
            }
            add_link(&mut stiffness, a, b, k);
            add_link(&mut damping, a, b, c);
        }
        let omega_dt = bound(&stiffness, &mass).sqrt() * dt;
        let damping_dt = bound(&damping, &mass) * dt;
        if !omega_dt.is_finite() || !damping_dt.is_finite() || omega_dt <= 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        if omega_dt > 0.25 || damping_dt > 0.25 {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let h = dt / 2.0;
        let effective = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let diagonal = if i == j { mass[i] } else { 0.0 };
                diagonal + h * damping[i][j] + h * (h * stiffness[i][j])
            })
        });
        let factor = factor(effective)?;
        Ok(Self {
            mass,
            stiffness,
            damping,
            factor,
            ground_k: coordinates.map(|c| c.stiffness.get()),
            ground_c: coordinates.map(|c| c.damping.get()),
            envelope,
            dt,
        })
    }

    pub fn initialize(
        &self,
        displacement: [Meters; N],
        velocity: [MetersPerSecond; N],
    ) -> Result<State<N>, PhysicsError> {
        let state = State {
            displacement,
            velocity,
        };
        self.energy(&state)?;
        Ok(state)
    }

    pub fn energy(&self, state: &State<N>) -> Result<Joules, PhysicsError> {
        let q = state.displacement.map(Meters::get);
        let v = state.velocity.map(MetersPerSecond::get);
        if q.iter()
            .any(|x| x.abs() > self.envelope.max_displacement.get())
            || v.iter().any(|x| x.abs() > self.envelope.max_velocity.get())
        {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let kinetic: f64 = (0..N).map(|i| 0.5 * self.mass[i] * v[i] * v[i]).sum();
        let potential = 0.5 * quadratic(&self.stiffness, &self.ground_k, &q);
        Joules::new(kinetic + potential)
    }

    pub(crate) fn time_step(&self) -> f64 {
        self.dt
    }

    pub(crate) fn port_response(
        &self,
        state: &State<N>,
        weights: &[f64; N],
        force: &[Newtons; N],
    ) -> Result<(f64, f64), PhysicsError> {
        self.energy(state)?;
        let q = state.displacement.map(Meters::get);
        let v = state.velocity.map(MetersPerSecond::get);
        let kq = multiply(&self.stiffness, &q);
        let rhs =
            std::array::from_fn(|i| self.mass[i] * v[i] + self.dt / 2.0 * (force[i].get() - kq[i]));
        let free = dot(weights, &solve(&self.factor, rhs));
        let y = dot(
            weights,
            &solve(&self.factor, weights.map(|w| self.dt / 2.0 * w)),
        );
        if !free.is_finite() || !y.is_finite() || y <= 0.0 {
            return Err(PhysicsError::InvalidParameter);
        }
        Ok((free, y))
    }

    /// Force vector held over dt. All coordinates are committed together.
    pub fn step(
        &self,
        state: &mut State<N>,
        force: [Newtons; N],
    ) -> Result<StepReport, PhysicsError> {
        let before = self.energy(state)?.get();
        let f = force.map(Newtons::get);
        if f.iter().any(|x| x.abs() > self.envelope.max_force.get()) {
            return Err(PhysicsError::OutsideEnvelope);
        }
        let q = state.displacement.map(Meters::get);
        let v = state.velocity.map(MetersPerSecond::get);
        let kq = multiply(&self.stiffness, &q);
        let rhs = std::array::from_fn(|i| self.mass[i] * v[i] + self.dt / 2.0 * (f[i] - kq[i]));
        let mid = solve(&self.factor, rhs);
        let mut trial = *state;
        for i in 0..N {
            trial.displacement[i] = Meters::new(q[i] + self.dt * mid[i])?;
            trial.velocity[i] = MetersPerSecond::new(2.0 * mid[i] - v[i])?;
        }
        let after = self.energy(&trial)?.get();
        let work = self.dt * dot(&f, &mid);
        let loss = self.dt * quadratic(&self.damping, &self.ground_c, &mid);
        let report = StepReport::new(before, after, work, loss, 0.0)?;
        *state = trial;
        Ok(report)
    }

    /// Continuous-time FRF, NOT the discretized step transfer. Input force
    /// distribution and observation velocity weights are dimensionless.
    /// Singular/ill-resolved systems are rejected, never regularized silently.
    pub fn admittance(
        &self,
        frequency: Hertz,
        input: [f64; N],
        output: [f64; N],
    ) -> Result<Admittance, PhysicsError> {
        let w = std::f64::consts::TAU * frequency.get();
        if w < 0.0 || !w.is_finite() {
            return Err(PhysicsError::InvalidParameter);
        }
        if input.iter().chain(output.iter()).any(|x| !x.is_finite()) {
            return Err(PhysicsError::NonFinite);
        }
        let n = 2 * N;
        let mut a = vec![vec![0.0; n + 1]; n];
        for i in 0..N {
            for j in 0..N {
                let inertia = if i == j { w * w * self.mass[i] } else { 0.0 };
                let real = self.stiffness[i][j] - inertia;
                let imag = w * self.damping[i][j];
                a[i][j] = real;
                a[i][j + N] = -imag;
                a[i + N][j] = imag;
                a[i + N][j + N] = real;
            }
            a[i][n] = input[i];
        }
        let x = eliminate(a)?;
        let re: f64 = (0..N).map(|i| -w * output[i] * x[i + N]).sum();
        let im: f64 = (0..N).map(|i| w * output[i] * x[i]).sum();
        if !re.is_finite() || !im.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(Admittance { re, im })
    }
}

// Offline real block system with partial pivoting; relative pivot floor is
// a deliberately conservative domain guard, not a condition-number estimate.
fn eliminate(mut a: Vec<Vec<f64>>) -> Result<Vec<f64>, PhysicsError> {
    let n = a.len();
    if a.iter().flatten().any(|x| !x.is_finite()) {
        return Err(PhysicsError::NumericalFailure);
    }
    let scale = a
        .iter()
        .flat_map(|row| row[..n].iter())
        .map(|x| x.abs())
        .fold(0.0, f64::max);
    for i in 0..n {
        let mut pivot = i;
        for j in i + 1..n {
            if a[j][i].abs() > a[pivot][i].abs() {
                pivot = j;
            }
        }
        if a[pivot][i].abs() <= scale * 1e-12 || a[pivot][i] == 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        a.swap(i, pivot);
        for j in i + 1..n {
            let ratio = a[j][i] / a[i][i];
            for k in i + 1..=n {
                let update = ratio * a[i][k];
                a[j][k] -= update;
            }
            a[j][i] = 0.0;
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|j| a[i][j] * x[j]).sum();
        x[i] = (a[i][n] - sum) / a[i][i];
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err(PhysicsError::NumericalFailure);
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope() -> OperatingEnvelope {
        OperatingEnvelope {
            max_displacement: Meters::new(0.05).unwrap(),
            max_velocity: MetersPerSecond::new(10.0).unwrap(),
            max_force: Newtons::new(1.0).unwrap(),
        }
    }

    fn mode() -> Coordinate {
        Coordinate::mode(Kilograms::new(0.02).unwrap(), Hertz::new(5.0).unwrap(), 0.0).unwrap()
    }

    fn link() -> Link {
        Link {
            a: 0,
            b: 1,
            stiffness: NewtonsPerMeter::new(12.0).unwrap(),
            damping: NewtonSecondsPerMeter::new(0.03).unwrap(),
        }
    }

    #[test]
    fn coupling_is_bidirectional_and_atomic() {
        let dt = Seconds::new(0.001).unwrap();
        let model = Model::prepare([mode(); 2], &[link()], envelope(), dt).unwrap();
        let mut state = model
            .initialize(
                [Meters::new(0.01).unwrap(), Meters::new(0.0).unwrap()],
                [MetersPerSecond::new(0.0).unwrap(); 2],
            )
            .unwrap();
        let zero = Newtons::new(0.0).unwrap();
        let report = model.step(&mut state, [zero; 2]).unwrap();
        assert!(state.velocity[1].get() > 0.0);
        assert!(state.velocity[0].get() < 0.0);
        assert!(report.residual.get().abs() < 1e-14);
        let original = state;
        let result = model.step(&mut state, [zero, Newtons::new(2.0).unwrap()]);
        assert_eq!(result, Err(PhysicsError::OutsideEnvelope));
        assert_eq!(state, original);
        let mut boundary = model
            .initialize(
                [Meters::new(0.05).unwrap(); 2],
                [MetersPerSecond::new(1.0).unwrap(); 2],
            )
            .unwrap();
        let original = boundary;
        assert_eq!(
            model.step(&mut boundary, [zero; 2]),
            Err(PhysicsError::OutsideEnvelope)
        );
        assert_eq!(boundary, original);
    }

    #[test]
    fn invalid_topology_and_singular_frf_are_rejected() {
        let dt = Seconds::new(0.001).unwrap();
        let mut invalid = link();
        invalid.b = 2;
        let result = Model::prepare([mode(); 2], &[invalid], envelope(), dt);
        assert!(matches!(result, Err(PhysicsError::InvalidParameter)));
        invalid.b = 1;
        invalid.damping = NewtonSecondsPerMeter::new(-1.0).unwrap();
        let result = Model::prepare([mode(); 2], &[invalid], envelope(), dt);
        assert!(matches!(result, Err(PhysicsError::InvalidParameter)));
        let unit =
            Coordinate::mode(Kilograms::new(1.0).unwrap(), Hertz::new(1.0).unwrap(), 0.0).unwrap();
        let model = Model::prepare([unit], &[], envelope(), dt).unwrap();
        assert!(
            model
                .admittance(Hertz::new(1.0).unwrap(), [1.0], [1.0])
                .is_err()
        );
    }

    #[test]
    fn modal_port_weights_are_work_conjugate() {
        let dt = Seconds::new(0.001).unwrap();
        let model = Model::prepare([mode(); 2], &[], envelope(), dt).unwrap();
        let hz = Hertz::new(3.7).unwrap();
        let one = model.admittance(hz, [1.0, 0.0], [1.0, 0.0]).unwrap();
        let both = model.admittance(hz, [2.0, -3.0], [2.0, -3.0]).unwrap();
        assert!((both.re - 13.0 * one.re).abs() < 1e-12);
        assert!((both.im - 13.0 * one.im).abs() < 1e-12);
    }
}
