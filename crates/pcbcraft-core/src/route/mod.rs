//! Routing. `walk`: path finding that respects the rules and walks around obstacles;
//! `auto` + `dsn`: simple autorouter and Specctra-style DSN/SES exchange. The interactive tool
//! lives in the PCB editor and calls `find_path`.

pub mod arcs;
pub mod auto;
pub mod autoroute2;
pub mod bus;
pub mod diffpair;
pub mod diffpair2;
pub mod dsn;
pub mod fanout;
pub mod modes;
pub mod shove;
pub mod shove2;
pub mod shove_geom;
pub mod walk;

use crate::model::{BoardArc, Layer, NetId, Pcb, Track, Via};
use crate::units::{Nm, Pt};

/// How the interactive router treats obstacles: ignore them (DRC flags the result),
/// walk around them, push (shove) other nets' tracks and vias, or hug obstacles as closely as the
/// rules allow while walking around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouterMode {
    Ignore,
    #[default]
    Walkaround,
    Push,
    Hug,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerStyle {
    /// 45° corners (default).
    Diagonal45,
    Orthogonal90,
    Any,
    /// 45° directions with arcs at the corners.
    Arc45,
    /// Any direction with arcs at the corners.
    ArcAny,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RouteRequest {
    pub net: NetId,
    pub start: Pt,
    pub start_layer: Layer,
    pub end: Pt,
    /// Layers the end may be reached on (a through pad: every copper layer).
    pub end_layers: Vec<Layer>,
    pub width: Nm,
    /// Copper clearance to other nets (from the Clearance rule if None).
    pub clearance: Option<Nm>,
    pub allow_vias: bool,
    pub via_dia: Nm,
    pub via_hole: Nm,
    pub corners: CornerStyle,
}

#[derive(Clone, Debug, Default)]
pub struct RouteResult {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    /// Arcs at the corners, same net and width.
    pub arcs: Vec<BoardArc>,
    /// Total copper length in mm (tracks and arcs).
    pub length_mm: f64,
}

/// Finds a clearance-respecting path. None when no path exists within the search limits.
/// With arc corners the path is smoothed and its corners rounded by `arcs::post_process`.
pub fn find_path(pcb: &Pcb, req: &RouteRequest) -> Option<RouteResult> {
    let found = walk::find_path(pcb, req)?;
    match req.corners {
        CornerStyle::Arc45 | CornerStyle::ArcAny => Some(arcs::post_process(pcb, req, found)),
        _ => Some(found),
    }
}

/// A request for the ratsnest connection between two points of `net`, with width/clearance/via
/// sizes from the board's rules.
pub fn request_for(pcb: &Pcb, net: NetId, a: Pt, a_layer: Layer, b: Pt, b_layers: Vec<Layer>) -> RouteRequest {
    use crate::model::rules::ObjectProps;
    // The net's name and class are what the rules match on.
    let props = match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    };
    // Width: the profile's width on the start layer, else the preferred width of the Width rule.
    let (_, rule_width, _) = pcb.rules.width(&props);
    let width = crate::board::impwidth::width_on(pcb, net, a_layer, rule_width);
    // Corner shape: the RoutingCorners rule (45° by default).
    let (style, _, _) = pcb.rules.routing_corners(&props);
    let corners = match style {
        crate::model::CornerShape::Diagonal45 => CornerStyle::Diagonal45,
        crate::model::CornerShape::Orthogonal90 => CornerStyle::Orthogonal90,
        crate::model::CornerShape::Arc45 => CornerStyle::Arc45,
        crate::model::CornerShape::ArcAny => CornerStyle::ArcAny,
    };
    // Via: the smallest drill and diameter of the RoutingVias rule, with the diameter grown just
    // enough to keep the annular ring of the MinimumAnnularRing rule (clamped to the rule's range).
    let (min_dia, max_dia, min_hole, _max_hole) = pcb.rules.via_size(&props);
    let hole = min_hole;
    let ring = pcb.rules.annular_ring(&props);
    let via_dia = Nm(min_dia.0.max(hole.0 + 2 * ring.0).min(max_dia.0));
    RouteRequest {
        net,
        start: a,
        start_layer: a_layer,
        end: b,
        end_layers: b_layers,
        width,
        // Resolved per obstacle from the Clearance rule.
        clearance: None,
        allow_vias: true,
        via_dia,
        via_hole: hole,
        corners,
    }
}
