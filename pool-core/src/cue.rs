//! Ball-cue interactions: the strike model of §6.
//!
//! The cue's direction arrives as a unit vector, so the core never has to call
//! `sin`/`cos` for the aim (§12.3).

use crate::config::TableConfig;
use crate::math::Vec3;
use crate::state::ShotInput;

/// The result of a cue strike.
#[derive(Clone, Copy, Debug)]
pub struct CueStrike {
    /// The cue ball's linear velocity after the strike.
    pub velocity: Vec3,
    /// The cue ball's angular velocity after the strike.
    pub angular_velocity: Vec3,
    /// The squirt angle, radians (always positive; the direction is in `squirt_sign`).
    pub squirt: f64,
    /// `-1` when the ball squirts towards `-u` (away from the side that was struck),
    /// `+1` otherwise.
    pub squirt_sign: f64,
    /// The impact parameter: the distance from the cue's line of travel to the
    /// ball's centre.
    pub impact_parameter: f64,
    /// True when the tip slipped off the ball (§6.3).
    pub miscue: bool,
}

/// Applies a cue strike to the cue ball (§6.2).
pub fn strike(input: &ShotInput, cfg: &TableConfig) -> CueStrike {
    let radius = cfg.ball.radius;
    let mass = cfg.ball.mass;

    let direction = match input.cue_direction.normalize() {
        Some(d) => d,
        None => {
            // A degenerate aim direction: nothing happens.
            return CueStrike {
                velocity: Vec3::ZERO,
                angular_velocity: Vec3::ZERO,
                squirt: 0.0,
                squirt_sign: 1.0,
                impact_parameter: 0.0,
                miscue: false,
            };
        }
    };

    // The horizontal direction of the side offset: `u = k x direction`, which is the
    // document's "+y" in its §6.2 frame.
    let side = Vec3::Z.cross(direction);
    let side = match side.normalize() {
        Some(s) => s,
        None => Vec3::X,
    };

    // The contact point on the ball, relative to its centre.
    let offset = side * input.contact_offset_x + Vec3::Z * input.contact_offset_y;

    // The impact parameter: the distance from the cue's axis to the ball's centre.
    let impact_parameter = offset.cross(direction).norm();

    // The miscue condition of §6.3: the tip holds only while
    // `b <= R * mu_cue / sqrt(1 + mu_cue^2)`. Past it the tip slides off the
    // ball, and the strike is the slipping one below - not a clean hit scaled
    // down to the limit, which would over-drive the ball with a full max-offset
    // strike the tip could never deliver.
    let limit = cfg.max_offset_without_miscue();
    if impact_parameter > limit && impact_parameter > 0.0 {
        return slip_strike(
            offset,
            impact_parameter,
            direction,
            input,
            cfg,
            radius,
            mass,
        );
    }

    // The linear velocity of the ball (§6.2), for a tip that holds.
    //
    // The impulse responds against the ball's effective mass at the contact
    // point, `1/m_eff = 1/m + b²/I = (1 + 5b²/(2R²))/m`, so
    //
    //     v_ball = (1 + e)·V / (1 + m/M + 5b²/(2R²))
    //
    // and an off-centre hit leaves the ball slower than a centre one (at
    // b = 0.5R it is 31% slower for a standard cue and ball). At `b = 0` this
    // is the centre-hit formula `(1 + e)·M·V/(m + M)`.
    let impact = offset.cross(direction).norm();
    let impact_ratio = if radius > 0.0 { impact / radius } else { 0.0 };
    let speed = (1.0 + cfg.cue.e_cue) * input.cue_speed
        / (1.0 + mass / cfg.cue.cue_mass + 2.5 * impact_ratio * impact_ratio);
    let speed = if speed.is_finite() { speed } else { 0.0 };

    // The squirt (§6.1): the calibration curve is looked up at the impact
    // parameter and the ball is deflected away from the side that was struck.
    //
    // The squirt comes from the tip *sliding* on the ball, and the tip slides
    // around the ball: only a **sideways** offset makes it slide sideways. A
    // tip above or below the centre gives follow or draw, and that shot goes
    // straight - the tip does not slide sideways at all. So the squirt is
    // looked up at the sideways part of the contact, and not at the whole
    // impact parameter, which counts a tip that is above or below the centre
    // as an off-centre hit as well.
    let lateral = offset.dot(side).abs();
    let b_over_r = if radius > 0.0 { lateral / radius } else { 0.0 };
    let squirt_deg = squirt_angle(b_over_r, cfg);
    let squirt_sign = if input.contact_offset_x >= 0.0 {
        -1.0
    } else {
        1.0
    };

    // The deflected direction: rotating the cue axis about the vertical by
    // `-squirt * sign` moves it away from the struck side.
    let angle = squirt_deg.to_radians() * squirt_sign;
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    let deflected = Vec3::new(
        direction.x * c - direction.y * s,
        direction.x * s + direction.y * c,
        direction.z,
    );

    let velocity = deflected * speed;

    // The spin (§6.2): `omega = (5/2) * (b / R) * (v_ball / R)`, about the axis
    // `r_c x direction`.
    let arm = offset.norm();
    let axis = offset.cross(direction);
    let angular_velocity = match axis.normalize() {
        Some(unit) => {
            let omega = 2.5 * (arm / radius) * (speed / radius);
            unit * omega
        }
        None => Vec3::ZERO,
    };

    CueStrike {
        velocity,
        angular_velocity,
        squirt: squirt_deg.to_radians(),
        squirt_sign,
        impact_parameter,
        miscue: false,
    }
}

/// The strike when the tip has slid off the ball (§6.3).
///
/// Past the miscue limit the tip cannot hold: the contact normal is tilted
/// `alpha` off the cue axis with `sin alpha = b/R`, so only `cos alpha` of the
/// cue's push runs along that normal, and the sliding tip's tangential pull is
/// capped at `mu_cue` times the normal impulse. The ball therefore leaves
/// slower than a clean hit at the limit, deflected away from the side that was
/// struck, and its spin comes only from the capped friction - nothing at all
/// when `mu_cue` is zero. At the limit itself `cos alpha = 1/sqrt(1 + mu_cue^2)`
/// and the slipping strike meets the clean strike of §6.2 exactly, so there is
/// no jump between holding and sliding, and no constant is tuned to make it so.
fn slip_strike(
    offset: Vec3,
    impact_parameter: f64,
    direction: Vec3,
    input: &ShotInput,
    cfg: &TableConfig,
    radius: f64,
    mass: f64,
) -> CueStrike {
    let mu = cfg.cue.mu_cue;
    let b_over_r = if radius > 0.0 {
        impact_parameter / radius
    } else {
        0.0
    };
    // A tip at or past the ball's edge grazes it: `sin alpha` saturates at 1
    // and the normal impulse, `cos alpha` of the cue's push, goes to zero.
    let sin_alpha = b_over_r.min(1.0);
    let cos_alpha = crate::math::safe_sqrt(1.0 - sin_alpha * sin_alpha);

    // The cue's longitudinal response at the attempted impact parameter: the
    // speed a clean hit at this offset would give (§6.2), the push the tip
    // delivers along the cue axis if it holds.
    let nominal = (1.0 + cfg.cue.e_cue) * input.cue_speed
        / (1.0 + mass / cfg.cue.cue_mass + 2.5 * b_over_r * b_over_r);
    let nominal = if nominal.is_finite() { nominal } else { 0.0 };

    // The contact frame. `s_hat` points from the centre to the cue's axis (the
    // struck side), `n_hat` is the contact normal - from the contact point
    // towards the centre - and `t_hat` the direction the tip slides across the
    // ball. All three are perpendicular to each other.
    let s_hat = match (offset - direction * offset.dot(direction)).normalize() {
        Some(s) => s,
        None => {
            return CueStrike {
                velocity: Vec3::ZERO,
                angular_velocity: Vec3::ZERO,
                squirt: 0.0,
                squirt_sign: 1.0,
                impact_parameter,
                miscue: true,
            };
        }
    };
    let n_hat = direction * cos_alpha - s_hat * sin_alpha;
    let t_hat = direction * sin_alpha + s_hat * cos_alpha;

    // The impulse: `cos alpha` of the cue's push runs along the normal, and the
    // sliding tip drags the ball tangentially with at most `mu_cue` of it.
    let velocity = (n_hat + t_hat * mu) * (nominal * cos_alpha);

    // The spin comes only from the tangential friction impulse, about the same
    // axis as a clean hit: `omega = (r x J_t)/I`, the moment arm being `R`.
    let omega = if radius > 0.0 {
        2.5 * mu * nominal * cos_alpha / radius
    } else {
        0.0
    };
    let angular_velocity = match offset.cross(direction).normalize() {
        Some(unit) => unit * omega,
        None => Vec3::ZERO,
    };

    // The deflection: the angle between the ball's velocity and the cue axis.
    // It opens away from the side that was struck, towards `-s_hat`.
    let squirt = match velocity.normalize() {
        Some(v) => libm::atan2(v.cross(direction).norm(), v.dot(direction)),
        None => 0.0,
    };
    let squirt_sign = if input.contact_offset_x >= 0.0 {
        -1.0
    } else {
        1.0
    };

    CueStrike {
        velocity,
        angular_velocity,
        squirt,
        squirt_sign,
        impact_parameter,
        miscue: true,
    }
}

/// The squirt angle, in degrees, for an impact parameter of `b_over_r` radii.
///
/// The curve is a calibration, not a closed form (§6.1): nearly linear up to
/// `b = 0.5R` and flattening beyond.
pub fn squirt_angle(b_over_r: f64, cfg: &TableConfig) -> f64 {
    let curve = &cfg.cue.squirt_curve;
    if curve.is_empty() {
        return 0.0;
    }
    let x = b_over_r.clamp(curve[0].0, curve[curve.len() - 1].0);
    let mut result = curve[curve.len() - 1].1;
    for pair in curve.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        if x >= x0 && x <= x1 {
            let span = x1 - x0;
            let t = if span.abs() > 0.0 {
                (x - x0) / span
            } else {
                0.0
            };
            result = y0 + t * (y1 - y0);
            break;
        }
        if x < x0 {
            result = y0;
            break;
        }
    }
    result * cfg.cue.squirt_scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::BallState;

    fn ball(cfg: &TableConfig) -> BallState {
        BallState::at_rest(cfg, 0, Vec3::ZERO)
    }

    #[test]
    fn centre_ball_hit_has_no_squirt_and_no_spin() {
        let cfg = TableConfig::default();
        let input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        let out = strike(&input, &cfg);
        assert!((out.squirt_deg_for_test()).abs() < 1e-12);
        assert!(out.angular_velocity.norm() < 1e-12);
        assert!(!out.miscue);
        // The velocity is along the cue axis.
        assert!((out.velocity.y).abs() < 1e-15);
    }

    #[test]
    fn side_english_gives_negative_omega_z_and_squirts_away() {
        let cfg = TableConfig::default();
        let mut input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        input.contact_offset_x = 0.01;
        let out = strike(&input, &cfg);
        assert!(
            out.angular_velocity.z < 0.0,
            "omega_z = {}",
            out.angular_velocity.z
        );
        assert!(
            out.velocity.y < 0.0,
            "the ball squirts away from the struck side"
        );
    }

    #[test]
    fn top_spin_gives_positive_omega_y() {
        let cfg = TableConfig::default();
        let mut input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        input.contact_offset_y = 0.01;
        let out = strike(&input, &cfg);
        assert!(out.angular_velocity.y > 0.0);
    }

    #[test]
    fn miscue_is_detected_beyond_51_percent_of_the_radius() {
        let cfg = TableConfig::default();
        let mut input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        input.contact_offset_x = 0.6 * cfg.ball.radius;
        let out = strike(&input, &cfg);
        assert!(out.miscue);
        // The tip slipped off: the attempt was beyond the limit.
        assert!(out.impact_parameter > cfg.max_offset_without_miscue());
    }

    #[test]
    fn a_miscue_loses_speed_and_spin_against_a_clean_hit_at_the_limit() {
        // A slipping tip transfers less impulse and less spin than the clean hit
        // at the hold limit (§6.3): the old clamp turned a miscue into a full
        // max-offset strike, which over-drove the ball.
        let cfg = TableConfig::default();
        let limit = cfg.max_offset_without_miscue();

        let mut at_limit = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        at_limit.contact_offset_x = limit;
        let clean = strike(&at_limit, &cfg);
        assert!(!clean.miscue, "the limit itself is a clean hit");

        for fraction in [0.6, 0.8] {
            let mut miscued = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
            miscued.contact_offset_x = fraction * cfg.ball.radius;
            let slip = strike(&miscued, &cfg);
            assert!(slip.miscue, "{fraction} R is past the limit");
            assert!(
                slip.velocity.norm() < clean.velocity.norm(),
                "a {fraction} R miscue ({} m/s) must be slower than a clean hit \
                 at the limit ({} m/s)",
                slip.velocity.norm(),
                clean.velocity.norm()
            );
            assert!(
                slip.angular_velocity.norm() < clean.angular_velocity.norm(),
                "a {fraction} R miscue must spin less than a clean hit at the limit"
            );
        }
    }

    #[test]
    fn a_lateral_slip_deflects_away_from_the_struck_side_deterministically() {
        // The tip is on the +y side (`side = k x direction` is +y for direction
        // +x), so the slipping ball deflects towards -y, away from the side that
        // was struck, and keeps travelling down the cue axis. The result is a
        // pure function of the input: the same strike twice gives the same bits.
        let cfg = TableConfig::default();
        let mut input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        input.contact_offset_x = 0.6 * cfg.ball.radius;
        let out = strike(&input, &cfg);
        assert!(out.miscue);
        assert!(
            out.velocity.y < 0.0,
            "the ball must squirt away from the struck +y side, got {:?}",
            out.velocity
        );
        assert!(
            out.velocity.x > 0.0,
            "the ball still travels down the cue axis"
        );
        assert!(out.squirt > 0.0, "the deflection angle is positive");
        assert_eq!(
            out.squirt_sign, -1.0,
            "the sign points at -u, away from the strike"
        );

        let again = strike(&input, &cfg);
        assert_eq!(out.velocity.x.to_bits(), again.velocity.x.to_bits());
        assert_eq!(out.velocity.y.to_bits(), again.velocity.y.to_bits());
        assert_eq!(out.velocity.z.to_bits(), again.velocity.z.to_bits());
    }

    #[test]
    fn a_slip_with_no_tip_friction_gives_no_spin() {
        // With `mu_cue = 0` the tip cannot hold at any offset and the capped
        // tangential impulse is zero, so the ball is pushed along the contact
        // normal but never spun (§6.3).
        let mut cfg = TableConfig::default();
        cfg.cue.mu_cue = 0.0;
        let mut input = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        input.contact_offset_x = 0.6 * cfg.ball.radius;
        let out = strike(&input, &cfg);
        assert!(out.miscue);
        assert!(
            out.angular_velocity.norm() < 1e-12,
            "a frictionless tip gives no spin, got {:?}",
            out.angular_velocity
        );
        assert!(out.velocity.norm() > 0.0, "the ball is still pushed");
    }

    #[test]
    fn the_slip_strike_meets_the_clean_strike_at_the_limit() {
        // The slip model is continuous with §6.2 at the miscue limit: a tip just
        // past the limit lands very close to the clean hit at the limit, so there
        // is no jump between holding and sliding.
        let cfg = TableConfig::default();
        let limit = cfg.max_offset_without_miscue();

        let mut at_limit = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        at_limit.contact_offset_x = limit;
        let clean = strike(&at_limit, &cfg);

        let mut just_past = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        just_past.contact_offset_x = limit * (1.0 + 1e-6);
        let slip = strike(&just_past, &cfg);
        assert!(slip.miscue);
        assert!(
            (slip.velocity.norm() - clean.velocity.norm()).abs() < 1e-4,
            "the slip strike jumped at the limit: {} vs {}",
            slip.velocity.norm(),
            clean.velocity.norm()
        );
    }

    #[test]
    fn an_off_centre_hit_leaves_the_ball_slower() {
        // The impulse responds against the ball's effective mass at the contact
        // point (section 6.2): `v_ball = (1 + e)·V / (1 + m/M + 5b²/2R²)`, so a
        // tip at `b = 0.5R` leaves the ball about 31% slower than a centre hit,
        // and the centre-hit formula is the `b = 0` case of it.
        let cfg = TableConfig::default();

        let centre = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        let centre_speed = strike(&centre, &cfg).velocity.norm();
        let centre_formula =
            (1.0 + cfg.cue.e_cue) * 2.0 * cfg.cue.cue_mass / (cfg.ball.mass + cfg.cue.cue_mass);
        assert!((centre_speed - centre_formula).abs() < 1e-12);

        let mut tipped = ShotInput::new(2.0, Vec3::X, vec![ball(&cfg)]);
        tipped.contact_offset_y = 0.5 * cfg.ball.radius;
        let out = strike(&tipped, &cfg);
        assert!(!out.miscue);
        let expected =
            (1.0 + cfg.cue.e_cue) * 2.0 / (1.0 + cfg.ball.mass / cfg.cue.cue_mass + 2.5 * 0.25);
        assert!((out.velocity.norm() - expected).abs() < 1e-12);

        let ratio = out.velocity.norm() / centre_speed;
        assert!(
            (ratio - 0.6874).abs() < 1e-3,
            "a tip at half a radius leaves the ball at {ratio} of the centre-hit speed"
        );
    }

    impl CueStrike {
        fn squirt_deg_for_test(&self) -> f64 {
            self.squirt.to_degrees()
        }
    }
}
