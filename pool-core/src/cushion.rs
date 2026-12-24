//! Ball-cushion collisions: the Han (2005) impulse model of §5.1 and the three rail
//! regimes of §11.3.
//!
//! The nose rubber is an *edge*, not a plane: the tip line at the nose height
//! `h_nose` that runs along the nose line. A ball meets it wherever its surface
//! reaches that line, and the contact normal points from the tip to the ball's
//! centre. For a ball resting on the bed that is the inclined face of §5.1 -
//! `eps = h_nose - R` and `theta = asin(eps / R)` - but the same edge serves a
//! lifted ball too, with a normal that rotates upwards with the ball's height and
//! above the nose height pushes the ball up instead of pressing it into the slate.
//! Nothing here stores a tuned epsilon, and the face tilt is not extrapolated past
//! the tip.

use crate::config::TableConfig;
use crate::geometry::RailGeometry;
use crate::math::Vec3;
use crate::quartic;
use crate::state::BallState;

/// The outcome of a cushion impact.
#[derive(Clone, Copy, Debug)]
pub struct CushionOutcome {
    /// The ball's velocity after the impact.
    pub velocity: Vec3,
    /// The ball's angular velocity after the impact.
    pub angular_velocity: Vec3,
    /// The normal impulse.
    pub jn: f64,
    /// The tangential impulse.
    pub jt: f64,
    /// The relative slip at the contact point.
    pub slip: f64,
    /// True when the contact sticks (the tangential impulse is not Coulomb limited).
    pub sticking: bool,
    /// The contact normal used.
    pub normal: Vec3,
}

/// Which surface of the rail the ball met (§11.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailRegime {
    /// The nose rubber: the ball's lowest point is at or below the nose height.
    NoseRubber,
    /// The rail structure above the nose rubber.
    RailStructure,
    /// The ball clears the rail entirely.
    ClearOfRail,
}

/// The Han impulse model in the rail's local frame (§5.1).
///
/// The local frame has `x` towards the rail, `y` along the rail and `z` up. The
/// contact face is inclined `theta` from the vertical, so the contact normal is
/// tilted by `theta` from the horizontal.
///
/// The sticking branch is written out component-wise in the document; the general
/// form below is the same thing and is used for the rail structure as well (with
/// `theta = 0`, i.e. a vertical wall).
///
/// The parameters are kept flat on purpose: they are the terms of the derivation
/// (contact frame, surface response and table), not a user-facing API to bundle.
#[allow(clippy::too_many_arguments)]
pub fn resolve_cushion(
    ball: &BallState,
    rail_normal: Vec3,
    rail_tangent: Vec3,
    sin_theta: f64,
    cos_theta: f64,
    e: f64,
    mu: f64,
    cfg: &TableConfig,
) -> CushionOutcome {
    // The contact point relative to the ball's centre, the contact tangent and the
    // contact normal, for a face inclined `theta` from the vertical.
    let radius = cfg.ball.radius;
    let contact_offset = rail_normal * (radius * cos_theta) + Vec3::Z * (radius * sin_theta);
    let tangent = rail_normal * sin_theta - Vec3::Z * cos_theta;
    let normal = rail_normal * -cos_theta - Vec3::Z * sin_theta;
    resolve_contact(
        ball,
        rail_tangent,
        contact_offset,
        tangent,
        normal,
        e,
        mu,
        cfg,
    )
}

/// The cushion impact against the nose rubber: a sphere against the nose *edge*
/// (§5.1). The tip line sits at the nose height, and the contact normal points
/// from the tip to the ball's centre.
///
/// The tilt of that normal follows the ball's height: horizontal when the centre is
/// at the nose height, `theta = asin(eps / R)` downwards for a ball resting on the
/// bed - which is the inclined face of §5.1 exactly - and upwards for a centre
/// above the nose height, so a jumping ball that clips the nose is deflected up
/// instead of being pressed into the slate. The nose tip radius is a shape
/// parameter and does not enter the impulse direction.
pub fn resolve_nose_cushion(
    ball: &BallState,
    rail_normal: Vec3,
    rail_tangent: Vec3,
    cfg: &TableConfig,
) -> CushionOutcome {
    let radius = cfg.ball.radius;
    // `phi`: the angle of the tip-to-centre line above the horizontal. At the
    // contact the centre is one radius from the tip line, so `sin(phi)` is the
    // height of the centre above the tip, over the radius.
    let sin_phi = ((ball.position.z - cfg.cushion.nose_height) / radius).clamp(-1.0, 1.0);
    let cos_phi = (1.0 - sin_phi * sin_phi).max(0.0).sqrt();
    let normal = rail_normal * -cos_phi + Vec3::Z * sin_phi;
    let tangent = rail_normal * -sin_phi - Vec3::Z * cos_phi;
    let contact_offset = normal * -radius;
    resolve_contact(
        ball,
        rail_tangent,
        contact_offset,
        tangent,
        normal,
        cfg.cushion.e_cushion,
        cfg.cushion.mu_cushion,
        cfg,
    )
}

/// The impulse model of §5.1 applied to an explicit contact frame: the contact
/// normal, the contact tangent and the contact offset, all in world coordinates.
///
/// The parameters are kept flat on purpose: they are the terms of the derivation
/// (contact frame, surface response and table), not a user-facing API to bundle.
#[allow(clippy::too_many_arguments)]
fn resolve_contact(
    ball: &BallState,
    rail_tangent: Vec3,
    contact_offset: Vec3,
    tangent: Vec3,
    normal: Vec3,
    e: f64,
    mu: f64,
    cfg: &TableConfig,
) -> CushionOutcome {
    let m = cfg.ball.mass;
    let inertia = cfg.moment_of_inertia();

    // The slip of the contact point over the (stationary) cushion.
    let contact_velocity = ball.velocity + ball.angular_velocity.cross(contact_offset);
    let s_x = contact_velocity.dot(tangent);
    let s_y = contact_velocity.dot(rail_tangent);
    let slip = (s_x * s_x + s_y * s_y).sqrt();

    // The normal approach speed, positive while the ball heads into the rail.
    let v_n = -ball.velocity.dot(normal);
    if v_n <= 0.0 {
        // The ball is not approaching the rail: there is no contact at all.
        return CushionOutcome {
            velocity: ball.velocity,
            angular_velocity: ball.angular_velocity,
            jn: 0.0,
            jt: 0.0,
            slip,
            sticking: true,
            normal,
        };
    }

    // The normal impulse. It stands on its own: a ball that is approaching the rail gets
    // bounced off it whether or not its contact point is slipping.
    let jn = (1.0 + e) * m * v_n;

    // The tangential impulse needs a slip to work against. A ball whose contact point is
    // instantaneously at rest has no slip, and then there is no friction impulse - but the
    // normal impulse still stands. Skipping it would let the ball through the rail, and
    // such a ball exists: a ball with exactly the backspin that cancels the contact
    // point's velocity at the rail has zero slip.
    let jt = if slip > 0.0 {
        let jt_stick = (2.0 / 7.0) * m * slip;
        jt_stick.min(mu * jn)
    } else {
        0.0
    };

    // The slip direction; the friction impulse always opposes the slip.
    let slip_dir = if slip > 0.0 {
        tangent * (s_x / slip) + rail_tangent * (s_y / slip)
    } else {
        Vec3::ZERO
    };
    let impulse = normal * jn - slip_dir * jt;

    CushionOutcome {
        velocity: ball.velocity + impulse / m,
        angular_velocity: ball.angular_velocity + contact_offset.cross(impulse) / inertia,
        jn,
        jt,
        slip,
        // The contact sticks when the impulse that would stop the slip is smaller than
        // the Coulomb limit.
        sticking: slip > 0.0 && (2.0 / 7.0) * m * slip <= mu * jn,
        normal,
    }
}

/// The regime a ball at height `z` meets (§11.3, and the `rail_regimes` block of the
/// `cushion_rebound` fixture).
pub fn regime_for_height(z: f64, radius: f64, cfg: &TableConfig) -> RailRegime {
    let lowest = z - radius;
    if lowest > cfg.cushion.rail_top_height {
        RailRegime::ClearOfRail
    } else if lowest > cfg.cushion.nose_height {
        RailRegime::RailStructure
    } else {
        RailRegime::NoseRubber
    }
}

/// The time of impact of a ball with a rail.
///
/// The rail is made of three surfaces (§11.3):
/// 1. the nose rubber: the nose *edge* - the tip line at the nose height, running
///    along the nose line. The ball meets it when its centre is one radius from
///    that line. Both the horizontal and the vertical position of the ball are
///    quadratic in `t` (the cloth friction and gravity), so the contact condition
///    is a **quartic**;
/// 2. the rail structure: a vertical face at the nose line, which is a quadratic;
/// 3. above the rail top the ball sails over the table.
///
/// A root of the contact condition is not yet an impact. The ball has to be
/// approaching the edge, the contact has to be in the nose regime, and the centre
/// has to be on the playing-surface side of the nose line, so that the edge is in
/// front of the ball and the impulse pushes it away from the rail rather than
/// further out of it. The earliest root that passes all three is the impact.
pub fn time_of_impact(
    ball: &BallState,
    accel: Vec3,
    rail: &RailGeometry,
    cfg: &TableConfig,
    horizon: f64,
) -> Option<(f64, RailRegime)> {
    let radius = ball.radius;
    let h_nose = cfg.cushion.nose_height;

    // The ball's motion in the rail's local frame: `x` towards the rail, `z` up.
    // The along-rail coordinate does not enter: the tip line runs along it, so
    // the distance from the centre to the line does not depend on it either.
    let x0 = ball.position.x * rail.normal.x + ball.position.y * rail.normal.y;
    let vx = ball.velocity.x * rail.normal.x + ball.velocity.y * rail.normal.y;
    let ax = accel.x * rail.normal.x + accel.y * rail.normal.y;
    let z0 = ball.position.z;
    let vz = ball.velocity.z;
    let az = accel.z;

    // Branch 1: the nose edge. The tip is on the nose line at the nose height, and
    // the contact condition
    //
    //   (x(t) - line_coord)^2 + (z(t) - h_nose)^2 = R^2
    //
    // is a quartic in `t`. The coefficients are collected from the two quadratics
    // `dx(t) = line_coord - x(t)` and `dz(t) = z(t) - h_nose`.
    let d0 = rail.line_coord - x0;
    let d1 = -vx;
    let d2 = -0.5 * ax;
    let h0 = z0 - h_nose;
    let h1 = vz;
    let h2 = 0.5 * az;
    let edge = [
        d2 * d2 + h2 * h2,
        2.0 * (d1 * d2 + h1 * h2),
        d1 * d1 + h1 * h1 + 2.0 * (d0 * d2 + h0 * h2),
        2.0 * (d0 * d1 + h0 * h1),
        d0 * d0 + h0 * h0 - radius * radius,
    ];

    let mut best: Option<(f64, RailRegime)> = None;

    for t in quartic::real_roots_in(&edge, crate::math::MIN_IMPACT_TIME, horizon) {
        if !(t > crate::math::MIN_IMPACT_TIME && t <= horizon) {
            continue;
        }
        // The ball's position at the root, in the local frame, and the velocities
        // that carry it there.
        let dx = d0 + d1 * t + d2 * t * t;
        let dz = h0 + h1 * t + h2 * t * t;
        let z = z0 + vz * t + 0.5 * az * t * t;
        // The ball has to be approaching the edge: the squared distance to the tip
        // line is decreasing.
        let v_dx = -(vx + ax * t);
        let v_dz = vz + az * t;
        if dx * v_dx + dz * v_dz >= 0.0 {
            continue;
        }
        // The edge has to be in front of the ball - the centre on the
        // playing-surface side of the nose line - so the impulse pushes the ball
        // away from the rail rather than through it.
        if dx < 0.0 {
            continue;
        }
        // The contact has to be on the nose rubber, not in the structure band or
        // above the rail (§11.3); the rubber model is never extrapolated upwards.
        if regime_for_height(z, radius, cfg) != RailRegime::NoseRubber {
            continue;
        }
        if best.is_none_or(|(bt, _)| bt > t) {
            best = Some((t, RailRegime::NoseRubber));
        }
    }

    // Branch 2: the vertical face of the rail structure, at the nose line. The
    // contact condition `x(t) = line_coord - R` is quadratic in `t`.
    let quad = 0.5 * ax;
    let lin = vx;
    let const_term = x0 - (rail.line_coord - radius);
    for t in quartic::quadratic_roots_abc(quad, lin, const_term) {
        if !(t > crate::math::MIN_IMPACT_TIME && t <= horizon) {
            continue;
        }
        // The crossing must enter the obstacle: the condition goes from negative
        // (clear of the face) to zero (in contact), i.e. it is increasing.
        let derivative = 2.0 * quad * t + lin;
        if derivative <= 0.0 {
            continue;
        }
        let z = z0 + vz * t + 0.5 * az * t * t;
        // The rubber branch above never reaches this regime, and the structure
        // branch never reaches the nose one: each branch answers for its own
        // surface only (§11.3).
        if regime_for_height(z, radius, cfg) != RailRegime::RailStructure {
            continue;
        }
        if best.is_none_or(|(bt, _)| bt > t) {
            best = Some((t, RailRegime::RailStructure));
        }
    }

    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TableConfig;
    use crate::geometry::TableGeometry;
    use crate::math::Vec3;

    #[test]
    fn square_hit_at_the_spec_height_presses_the_ball_into_the_slate() {
        let cfg = TableConfig::default();
        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);
        ball.angular_velocity = Vec3::new(0.0, 2.0 / cfg.ball.radius, 0.0);
        let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
        assert!(
            (out.velocity.z - -0.4567736244323732).abs() < 1e-12,
            "vz = {}",
            out.velocity.z
        );
        assert!(out.velocity.z < 0.0);
    }

    #[test]
    fn low_nose_launches_the_ball_upward() {
        let cfg = TableConfig::default();
        // 0.500 D: the nose sits at the ball's centre, so eps = 0 and theta = 0.
        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);
        ball.angular_velocity = Vec3::new(0.0, 2.0 / cfg.ball.radius, 0.0);
        let out = resolve_cushion(&ball, Vec3::X, Vec3::Y, 0.0, 1.0, 0.75, 0.14, &cfg);
        assert!(
            (out.velocity.z - 0.49).abs() < 1e-12,
            "vz = {}",
            out.velocity.z
        );
    }

    #[test]
    fn a_ball_with_no_slip_at_the_rail_is_still_bounced_off_it() {
        // The slip at the contact is the contact point's velocity in the tangent plane.
        // With a nose at the ball's centre height the tangent plane is vertical, so a
        // ball that is moving straight at the rail with no spin has *no* slip at all -
        // and it is still approaching the rail. The normal impulse must be applied: an
        // early return on "no slip" would let the ball through the rail.
        let cfg = TableConfig::default();
        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);

        // theta = 0: the nose sits at the ball's centre.
        let out = resolve_cushion(&ball, Vec3::X, Vec3::Y, 0.0, 1.0, 0.75, 0.14, &cfg);
        assert_eq!(out.slip, 0.0, "the ball is set up with no slip");
        assert!(out.jn > 0.0, "the normal impulse must not be skipped");
        assert_eq!(out.jt, 0.0, "there is no friction impulse without a slip");
        // The ball came off the rail: it is travelling away from it.
        assert!(out.velocity.x < 0.0, "vx = {}", out.velocity.x);
    }

    #[test]
    fn a_ball_whose_slip_cancels_at_the_rail_is_still_bounced_off_it() {
        // The same thing with the contact tilt of the specified nose: a ball with
        // exactly the backspin that cancels the contact point's velocity has no slip
        // at the contact, and still has to be bounced off the rail.
        let cfg = TableConfig::default();
        let geom = TableGeometry::new(&cfg);
        let sin_theta = geom.cushion.sin_theta;

        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);
        // `s_x = v_x sin(theta) + R omega_y`, so this cancels the slip.
        ball.angular_velocity = Vec3::new(0.0, -2.0 * sin_theta / cfg.ball.radius, 0.0);

        let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
        assert!(
            out.slip < 1e-15,
            "the ball is set up with no slip, got {}",
            out.slip
        );
        assert!(out.jn > 0.0, "the normal impulse must not be skipped");
        // The ball came off the rail: it is travelling away from it.
        assert!(out.velocity.x < 0.0, "vx = {}", out.velocity.x);
    }

    #[test]
    fn rebound_angle_does_not_depend_on_the_incident_speed() {
        let cfg = TableConfig::default();
        let mut angles = Vec::new();
        for speed in [1.0, 2.0, 4.0] {
            let inc = 30.0_f64.to_radians();
            let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
            ball.velocity = Vec3::new(speed * inc.cos(), speed * inc.sin(), 0.0);
            ball.angular_velocity = Vec3::new(
                -ball.velocity.y / cfg.ball.radius,
                ball.velocity.x / cfg.ball.radius,
                0.0,
            );
            let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
            let angle = out.velocity.y.atan2(-out.velocity.x).to_degrees();
            angles.push(angle);
        }
        assert!((angles[0] - angles[1]).abs() < 1e-9);
        assert!((angles[1] - angles[2]).abs() < 1e-9);
    }

    #[test]
    fn a_resting_ball_still_meets_the_face_tilt() {
        // The edge model reproduces the inclined face of §5.1 for the ball that
        // rests on the bed: the contact is at the nose height, and the normal tilts
        // down by `theta = asin(eps / R)`, the same normal the face model gives.
        let cfg = TableConfig::default();
        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.ball.radius));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);
        let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
        assert!(out.normal.z < 0.0, "the face normal tilts down");
        // The tilt is exactly the configured one, and the normal is exactly the
        // face model's normal: `-(cos(theta), 0, sin(theta))` reversed is what the
        // edge gives for a centre one radius below the tip line... one radius at
        // `eps` below it.
        let theta = cfg.contact_tilt();
        let phi = (-out.normal.z).asin();
        assert!((phi - theta).abs() < 1e-12, "phi = {phi}, theta = {theta}");
        assert!((theta.to_degrees() - 15.684571679006801).abs() < 1e-9);
        let face = resolve_cushion(
            &ball,
            Vec3::X,
            Vec3::Y,
            libm::sin(theta),
            libm::cos(theta),
            cfg.cushion.e_cushion,
            cfg.cushion.mu_cushion,
            &cfg,
        );
        assert!((out.normal - face.normal).norm() < 1e-12);
        assert!((out.velocity - face.velocity).norm() < 1e-12);
    }

    #[test]
    fn the_edge_normal_points_from_the_tip_to_the_centre() {
        // Above the nose height the nose is an edge, not a face: the normal points
        // from the tip line to the ball's centre, so it tilts *upwards*, and the
        // tilt grows with the height of the centre. The issue's table pins the
        // angles: at 38.1, 44.6, 49.7 and 59.8 mm the normal is 3.6, 16.9, 27.9 and
        // 55.2 degrees up.
        let cfg = TableConfig::default();
        let cases = [
            (0.0381_f64, 3.6_f64),
            (0.0446, 16.9),
            (0.0497, 27.9),
            (0.0598, 55.2),
        ];
        for (z_c, expected_deg) in cases {
            let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, z_c));
            ball.velocity = Vec3::new(2.0, 0.0, 0.0);
            let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
            assert!(
                out.normal.z > 0.0,
                "the normal must tilt up at a centre of {z_c} m"
            );
            // The exact tilt: `asin((z_c - h_nose) / R)`.
            let exact = libm::asin((z_c - cfg.cushion.nose_height) / cfg.ball.radius).to_degrees();
            let phi = libm::asin(out.normal.z).to_degrees();
            assert!(
                (phi - exact).abs() < 1e-9,
                "the normal angle at {z_c} m was {phi}, expected {exact}"
            );
            // And the issue's own figures, to the precision they are quoted at.
            assert!(
                (phi - expected_deg).abs() < 0.5,
                "the normal angle at {z_c} m was {phi}, the issue says {expected_deg}"
            );
        }
    }

    #[test]
    fn a_centre_at_the_nose_height_meets_the_edge_horizontally() {
        // At the nose height the tip-to-centre line is horizontal: the normal has
        // no vertical component at all, so a ball moving straight at the rail is
        // bounced straight back with nothing downwards - the edge gives it no
        // vertical impulse at all.
        let cfg = TableConfig::default();
        let mut ball = BallState::at_rest(&cfg, 0, Vec3::new(0.5, 0.5, cfg.cushion.nose_height));
        ball.velocity = Vec3::new(2.0, 0.0, 0.0);
        let out = resolve_nose_cushion(&ball, Vec3::X, Vec3::Y, &cfg);
        assert_eq!(out.normal.z, 0.0);
        assert!(
            (out.normal.x + 1.0).abs() < 1e-12,
            "the normal is away from the rail"
        );
        assert!(
            out.jn > 0.0,
            "the ball is approaching the rail and is bounced off it"
        );
        assert_eq!(out.velocity.z, 0.0, "the edge gives no vertical impulse");
        assert!(out.velocity.x < 0.0, "the ball came back off the rail");
    }
}
