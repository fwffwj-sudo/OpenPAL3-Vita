//! 0x420940 populates a layer-local byte map before pursuit checks.
//! Only the model footprint and object filtering are evaluated here.
//! The scene supplies the current transform and owns the map.

use super::nav_cell;

/// Layer overlay work requested by 0x42AD40 for an ordinary object.
/// The caller filters by nav layer and handles the special name check.
/// +24 is a pair of bytes, not a single passability flag.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Overlay {
    pub rectangle: bool,
    pub model: bool,
    pub pass: u8,
}

impl Overlay {
    /// SCN +48, +24, +4c, +58, +03. For type 37 the last input is the
    /// world switch at 0xD8BC38 instead. An object can request both a
    /// transformed model and the inclusive nav trigger rectangle.
    pub(crate) fn for_node(
        kind: u8,
        w24: u16,
        param_x: i32,
        second_z: i32,
        switch_state: u8,
    ) -> Self {
        let mut result = Self {
            rectangle: false,
            model: true,
            pass: (w24 >> 8) as u8,
        };
        match kind {
            1 | 2 | 8 | 12 | 16 | 19 | 23 | 26 | 30 | 41 | 42 => result.pass = 0,
            5 | 7 => {
                result.pass = 1;
                result.rectangle = w24 & 1 != 0;
            }
            11 => result.pass = u8::from(param_x == 1),
            13 => {}
            17 => result.pass = param_x as u8,
            22 => result.pass = second_z as u8,
            24 | 31 => result.model = false,
            25 => {
                result.model = param_x == 0;
                if result.model {
                    result.pass = 0;
                }
            }
            28 => {
                result.model = param_x == 1;
                if result.model {
                    result.pass = switch_state;
                }
            }
            29 | 33 | 34 | 38 | 40 => result.pass = 1,
            // 0x42C280 installs the selected model before 0x42A010.
            37 => result.pass = switch_state,
            _ => {
                result.model = false;
                result.rectangle = w24 & 1 != 0;
                if kind == 36 {
                    result.pass = 1;
                }
            }
        }
        result
    }
}

type Point = [i32; 2];
type Vector = [f32; 3];

#[derive(Clone, Copy)]
struct BoxProjection {
    center: Vector,
    size: Vector,
    axes: [Vector; 3],
    minimum: [f32; 2],
}

#[derive(Debug, Eq, PartialEq)]
enum Region {
    Rectangle(Point, Point),
    Circle(Point, i32),
    Face([Point; 4]),
}

// 0x42A0A4 modifies *whole* extents before obtaining world corners.
// A small object can even acquire a negative extent at this point.
fn extents(kind: u8, param_x: i32, [x, y, z]: Vector) -> Vector {
    let [dx, dz] = match kind {
        5 | 23 => [30., 30.],
        7 if x > z => [54., -30.],
        7 => [-30., 54.],
        11 if param_x == 1 => [30., 30.],
        11 | 26 => [0., 0.],
        19 => [-42., 18.],
        22 | 34 if x > z => [18., -18.],
        22 | 34 => [-18., 18.],
        29 | 33 => [-18., -18.],
        _ => [18., 18.],
    };
    [x + dx, y, z + dz]
}

impl BoxProjection {
    fn transform(&self, point: Vector) -> Vector {
        std::array::from_fn(|i| {
            let [x, y, z] =
                std::array::from_fn(|j| f64::from(self.axes[j][i]) * f64::from(point[j]));
            ((if i == 0 { x + y + z } else { y + z + x }) + f64::from(self.center[i])) as f32
        })
    }

    fn region(self, kind: u8, param_x: i32, special_scene: bool) -> Region {
        let full = extents(kind, param_x, self.size);
        if matches!(kind, 37 | 38 | 42) {
            let radius = if kind == 42 {
                3
            } else {
                ((full[0].min(full[2]) as f64 / 12.) as i32) / 2 + i32::from(kind == 38)
            };
            return Region::Circle(nav_cell(self.center, self.minimum), radius);
        }
        let [x, y, z] = full.map(|v| v * 0.5);
        let corners = [
            [-x, y, z],
            [x, y, z],
            [x, -y, z],
            [-x, -y, z],
            [-x, y, -z],
            [x, y, -z],
            [x, -y, -z],
            [-x, -y, -z],
        ]
        .map(|p| self.transform(p));
        if kind == 11 || (matches!(kind, 22 | 23) && special_scene) {
            let cells = corners.map(|p| nav_cell(p, self.minimum));
            return Region::Rectangle(
                std::array::from_fn(|i| cells.iter().map(|p| p[i]).min().unwrap()),
                std::array::from_fn(|i| cells.iter().map(|p| p[i]).max().unwrap()),
            );
        }
        // 0x42A678 picks the flattest nondegenerate face. The score
        // sums *three* successive edge differences; it is not an area.
        let faces = [
            [0, 1, 2, 3],
            [4, 5, 6, 7],
            [0, 4, 7, 3],
            [1, 5, 6, 2],
            [4, 5, 1, 0],
            [7, 6, 2, 3],
        ];
        let mut best = f32::MAX;
        let mut selected = faces[0];
        for face in faces {
            let span = |i: usize| {
                let [a, b, c, d] = face.map(|j| corners[j][i]);
                (f64::from(a) - f64::from(b)).abs()
                    + f64::from((c - d).abs())
                    + f64::from((b - c).abs())
            };
            let score = span(1);
            if score < f64::from(best) && span(0) > f64::from(0.05_f32) && (span(2) as f32) > 0.05 {
                selected = face;
                best = score as f32;
            }
        }
        Region::Face(selected.map(|j| nav_cell(corners[j], self.minimum)))
    }
}

/// 0x42FEC0 and 0x42FF40 both widen a narrow interval before clipping.
/// Truncation is toward zero. The upper bound is excluded.
fn scan_span(a: i32, b: i32, end: i32) -> std::ops::Range<i32> {
    let (lo, hi) = (a.min(b), a.max(b));
    let (lo, hi) = if i64::from(hi) - i64::from(lo) < 4 {
        let mid = (f64::from(lo) + f64::from(hi)) * 0.5;
        ((mid - 2.5) as i32, (mid + 2.5) as i32)
    } else {
        (lo, hi)
    };
    lo.max(0)..hi.min(end)
}

fn crossings(points: [Point; 4], x: i32) -> Option<[i32; 2]> {
    let mut found = [0; 2];
    let mut count = 0;
    for i in 0..4 {
        let [u, v] = points[i];
        let [s, t] = points[(i + 1) % 4];
        if u == s {
            if x == u {
                return Some([v, t]);
            }
        } else if u.min(s) < x && x <= u.max(s) {
            // 0x4300A0 uses the line intercept, adds 0.5 and truncates.
            let slope = (f64::from(t) - f64::from(v)) / (f64::from(s) - f64::from(u));
            let z = ((f64::from(v) - slope * f64::from(u)) + slope * f64::from(x) + 0.5) as i32;
            if v.min(t) <= z && z <= v.max(t) {
                if count < 2 {
                    found[count] = z;
                }
                count += 1;
            }
        }
    }
    (count == 2).then_some(found)
}

impl Region {
    fn visit(self, dimensions: [usize; 2], mut put: impl FnMut(i32, i32)) {
        let [width, height] = dimensions.map(|d| i32::try_from(d).unwrap_or(i32::MAX));
        match self {
            Self::Rectangle([x0, z0], [x1, z1]) => {
                for z in z0.max(0)..=z1.min(height - 1) {
                    for x in x0.max(0)..=x1.min(width - 1) {
                        put(x, z);
                    }
                }
            }
            Self::Circle([cx, cz], radius) => {
                for z in
                    cz.saturating_sub(radius).max(0)..=cz.saturating_add(radius).min(height - 1)
                {
                    for x in
                        cx.saturating_sub(radius).max(0)..=cx.saturating_add(radius).min(width - 1)
                    {
                        let dx = i64::from(x) - i64::from(cx);
                        let dz = i64::from(z) - i64::from(cz);
                        if dx * dx + dz * dz <= i64::from(radius).pow(2) {
                            put(x, z);
                        }
                    }
                }
            }
            Self::Face(points) => {
                let xs = points.map(|p| p[0]);
                for x in scan_span(*xs.iter().min().unwrap(), *xs.iter().max().unwrap(), width) {
                    if let Some([a, b]) = crossings(points, x) {
                        for z in scan_span(a, b, height) {
                            put(x, z);
                        }
                    }
                }
            }
        }
    }
}

impl Overlay {
    /// The SCN nav trigger rectangle includes both authored bounds.
    pub(crate) fn rectangle_cells(
        min: Point,
        max: Point,
        dimensions: [usize; 2],
        put: impl FnMut(i32, i32),
    ) {
        Region::Rectangle(min, max).visit(dimensions, put);
    }

    /// 0x42A010/0x429EE0, with local full extents and world-space axes in
    /// X, Y, Z order. The two special scene names for 22/23 are absent
    /// from the image, so ordinary lookup uses the default face path.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn model_cells(
        kind: u8,
        param_x: i32,
        center: Vector,
        size: Vector,
        axes: [Vector; 3],
        minimum: [f32; 2],
        dimensions: [usize; 2],
        put: impl FnMut(i32, i32),
    ) {
        BoxProjection {
            center,
            size,
            axes,
            minimum,
        }
        .region(kind, param_x, false)
        .visit(dimensions, put);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn overlay_trigger_and_model_use_different_clipping() {
        assert_eq!(
            Overlay::for_node(5, 1, 0, 0, 0),
            Overlay {
                rectangle: true,
                model: true,
                pass: 1
            }
        );
        assert_eq!(
            Overlay::for_node(11, 0, 1, 0, 0),
            Overlay {
                rectangle: false,
                model: true,
                pass: 1
            }
        );
        assert_eq!(Overlay::for_node(37, 0, 0, 0, 7).pass, 7);
        let mut touched = vec![];
        Overlay::rectangle_cells([-1, -1], [1, 0], [5, 4], |x, z| touched.push([x, z]));
        assert_eq!(touched, [[0, 0], [1, 0]]);
        touched.clear();
        Overlay::model_cells(
            37,
            0,
            [96., 0., 96.],
            [24., 24., 48.],
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            [0.; 2],
            [16; 2],
            |x, z| touched.push([x, z]),
        );
        assert_eq!(touched, [[8, 7], [7, 8], [8, 8], [9, 8], [8, 9]]);
    }

    #[test]
    #[ignore = "needs PAL3_SETTLEMENT_ROUTES"]
    fn native_sight_object_index_and_projected_model_cells() {
        type Node = (u8, u16, i32, i32, bool, u8, u8, i32, i32, i32, i32);
        #[derive(Deserialize)]
        struct Trace {
            index: Vec<Layer>,
            boxes: Vec<Sample>,
        }
        #[derive(Deserialize)]
        struct Layer {
            nodes: Vec<Node>,
            layer: u8,
            #[serde(rename = "match")]
            skip: bool,
            world: u8,
            rectangles: usize,
            models: usize,
            cells: Vec<u8>,
            flags: Vec<u8>,
        }
        #[derive(Deserialize)]
        struct Sample {
            kind: u8,
            param: i32,
            center: Vector,
            size: Vector,
            named: bool,
            cells: Vec<usize>,
            axes: [Vector; 3],
            extents: Vector,
            points: Vec<Point>,
            round: Option<[i32; 3]>,
            rect: Option<[i32; 4]>,
        }
        let trace: Trace = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETTLEMENT_ROUTES").unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(trace.index.len(), 1159);
        for (index, layer) in trace.index.into_iter().enumerate() {
            let mut cells = vec![255; 20];
            let mut rectangles = 0;
            let mut models = 0;
            let mut flags = vec![];
            for (id, (kind, w24, param, second, _active, switch, nav, x, z, ex, ez)) in
                layer.nodes.into_iter().enumerate()
            {
                if layer.skip || nav != layer.layer {
                    flags.push((w24 >> 8) as u8);
                    continue;
                }
                let request = Overlay::for_node(
                    kind,
                    w24,
                    param,
                    second,
                    if kind == 37 { layer.world } else { switch },
                );
                models += usize::from(request.model);
                flags.push(request.pass);
                if request.rectangle {
                    rectangles += 1;
                    Overlay::rectangle_cells([x, z], [ex, ez], [5, 4], |x, z| {
                        cells[(5 * z + x) as usize] = id as u8
                    });
                }
            }
            assert_eq!(
                (rectangles, models, flags, cells),
                (layer.rectangles, layer.models, layer.flags, layer.cells),
                "layer {index}"
            );
        }
        assert_eq!(trace.boxes.len(), 837);
        for (index, row) in trace.boxes.into_iter().enumerate() {
            let Sample {
                kind,
                param,
                center,
                size,
                axes,
                named,
                ..
            } = row;
            let projection = BoxProjection {
                center,
                size,
                axes,
                minimum: [0.; 2],
            };
            assert_eq!(extents(kind, param, size), row.extents, "extent {index}");
            let expected = if let Some([x, z, r]) = row.round {
                Region::Circle([x, z], r)
            } else if let Some([x, z, ex, ez]) = row.rect {
                Region::Rectangle([x, z], [ex, ez])
            } else {
                Region::Face(row.points.try_into().unwrap())
            };
            let actual = projection.region(kind, param, named);
            assert_eq!(actual, expected, "region {index}");
            let mut cells = vec![];
            let put = |x: i32, z: i32| cells.push((16 * z + x) as usize);
            if named {
                actual.visit([16; 2], put);
            } else {
                Overlay::model_cells(kind, param, center, size, axes, [0.; 2], [16; 2], put);
            }
            cells.sort_unstable();
            assert_eq!(cells, row.cells, "cells {index} kind {kind}");
        }
    }
}
