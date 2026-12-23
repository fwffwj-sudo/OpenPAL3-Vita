//! Native field-enemy path search. Player clicks use a different navigator.
use super::{ContactBody, difference, length, line_clear, nav_cell, unit};
use std::collections::BTreeMap;

type Point = [f32; 3];
type Cell = [i32; 2];
const NEIGHBORS: [Cell; 8] = [
    [0, -1],
    [0, 1],
    [-1, 0],
    [1, 0],
    [-1, -1],
    [1, 1],
    [1, -1],
    [-1, 1],
];

/// 0x413010. A leader on the other floor can only be pursued via
/// one of the eight paired NAV rectangles near the enemy.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Passage {
    #[default]
    Same,
    Seek(usize, Point),
    Unavailable,
}

pub(super) trait Routes {
    fn passage(&self) -> Passage {
        Passage::Same
    }
    fn visible(&mut self, from: Point, to: Point) -> bool;
    fn search(&mut self, from: Point, to: Point) -> Vec<Point>;
}

pub(crate) struct Grid<F> {
    pub minimum: [f32; 2],
    pub passage: Passage,
    // Raw NAV clearance, passability including the current SCN overlay, ground Y.
    pub sample: F,
}

impl<F: FnMut(i32, i32) -> Option<(u8, bool, f32)>> Grid<F> {
    pub(crate) fn ground(&mut self, position: Point) -> Option<f32> {
        let [x, z] = nav_cell(position, self.minimum);
        let (_, clear, y) = (self.sample)(x, z)?;
        clear.then_some(y)
    }
}

impl<F: FnMut(i32, i32) -> Option<(u8, bool, f32)>> Routes for Grid<F> {
    fn passage(&self) -> Passage {
        self.passage
    }
    fn visible(&mut self, from: Point, to: Point) -> bool {
        line_clear(
            nav_cell(from, self.minimum),
            nav_cell(to, self.minimum),
            |x, z| (self.sample)(x, z).is_some_and(|c| c.1),
        )
    }

    fn search(&mut self, from: Point, to: Point) -> Vec<Point> {
        let start = nav_cell(from, self.minimum);
        let goal = nav_cell(to, self.minimum);
        find(start, goal, &mut self.sample)
            .into_iter()
            .map(|[x, z]| {
                [
                    self.minimum[0] + (x as f32 + 0.5) * 12.,
                    0.,
                    self.minimum[1] + (z as f32 + 0.5) * 12.,
                ]
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
struct Node {
    cell: Cell,
    parent: Option<usize>,
    cost: f32,
    remaining: f32,
    weight: f32,
    closed: bool,
}

impl Node {
    fn score(&self) -> f32 {
        self.cost + self.remaining
    }
}

// 0x56a5e0. Passable overlay cells can have clearance zero or one.
fn weight(clearance: u8) -> f32 {
    match clearance {
        2 => 1.5,
        3 => 1.25,
        _ => 1.,
    }
}

fn distance(a: Cell, b: Cell, scale: f32, base: f32) -> f32 {
    let [dx, dz] = std::array::from_fn(|i| f64::from(a[i]) - f64::from(b[i]));
    ((dx * dx + dz * dz).sqrt() * f64::from(scale) + f64::from(base)) as f32
}

fn neighbors([x, z]: Cell) -> impl Iterator<Item = Cell> {
    NEIGHBORS.map(|[dx, dz]| [x + dx, z + dz]).into_iter()
}

/// 0x4015b0. A shortcut to a closed node can lower the cost of its
/// successors. Open nodes have no outgoing links yet. No queue re-sort.
fn relax(nodes: &mut [Node], known: &BTreeMap<Cell, usize>, first: usize) {
    let mut stack = vec![first];
    while let Some(index) = stack.pop() {
        let node = nodes[index];
        if !node.closed {
            continue;
        }
        for cell in neighbors(node.cell) {
            let Some(&next) = known.get(&cell) else {
                continue;
            };
            let to = &mut nodes[next];
            let cost = distance(node.cell, cell, to.weight, node.cost);
            if cost < to.cost {
                to.cost = cost;
                to.parent = Some(index);
                stack.push(next);
            }
        }
    }
}

/// 0x408460, 0x401070, 0x4012a0. A blocked start aborts. A blocked
/// goal survives 0x421710 (the scan starts at the blocked end), so the
/// closest expanded cell is still usable. Only the destination of a
/// diagonal move is tested. The PC linked list inserts before equal f.
fn find(
    start: Cell,
    goal: Cell,
    mut sample: impl FnMut(i32, i32) -> Option<(u8, bool, f32)>,
) -> Vec<Cell> {
    let Some((clearance, true, _)) = sample(start[0], start[1]) else {
        return vec![];
    };
    if start == goal {
        return vec![];
    }
    let goal_weight = weight(sample(goal[0], goal[1]).map_or(0, |v| v.0));
    let mut nodes = vec![Node {
        cell: start,
        parent: None,
        cost: 0.,
        remaining: distance(start, goal, goal_weight, 0.),
        weight: weight(clearance),
        closed: false,
    }];
    let mut known = BTreeMap::from([(start, 0usize)]);
    let mut open = vec![0usize];
    let mut best = 0;
    for _ in 0..300 {
        let Some(index) = open.pop() else {
            break;
        };
        nodes[index].closed = true;
        let node = nodes[index];
        if node.cell == goal {
            best = index;
            break;
        }
        if node.remaining < nodes[best].remaining {
            best = index;
        }
        for cell in neighbors(node.cell) {
            if let Some(&old) = known.get(&cell) {
                let cost = distance(node.cell, cell, nodes[old].weight, node.cost);
                if cost < nodes[old].cost {
                    nodes[old].parent = Some(index);
                    nodes[old].cost = cost;
                    if nodes[old].closed {
                        relax(&mut nodes, &known, old);
                    }
                }
                continue;
            }
            let Some((clearance, true, _)) = sample(cell[0], cell[1]) else {
                continue;
            };
            let weight = weight(clearance);
            let added = Node {
                cell,
                parent: Some(index),
                cost: distance(node.cell, cell, weight, node.cost),
                remaining: distance(cell, goal, goal_weight, 0.),
                weight,
                closed: false,
            };
            // Existing nodes can have reduced cost in place. Scan from
            // the front of the original linked list even in that case.
            let before = open
                .iter()
                .rev()
                .take_while(|&&i| nodes[i].score() < added.score())
                .count();
            open.insert(open.len() - before, nodes.len());
            known.insert(cell, nodes.len());
            nodes.push(added);
        }
    }
    if best == 0 {
        return vec![];
    }
    let mut result = Vec::new();
    let mut next = Some(best);
    while let Some(id) = next {
        result.push(nodes[id].cell);
        next = nodes[id].parent;
    }
    result.reverse();
    result.truncate(256);
    result
}

fn dot(a: Point, b: Point) -> f32 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn offset(p: Point, dir: Point, distance: f32) -> Point {
    std::array::from_fn(|i| p[i] + dir[i] * distance)
}

struct Projection {
    nearest: Point,
    direction: Point,
    distance: f32,
    traveled: f32,
    total: f32,
}

/// 0x407ec0 / 0x408010 project two different probes onto the path.
/// A first tie wins, including the shared endpoint of two segments.
fn project(path: &[Point], position: Point) -> Projection {
    let mut result = Projection {
        nearest: path[0],
        direction: [0.; 3],
        distance: f32::MAX,
        traveled: 0.,
        total: 0.,
    };
    for pair in path.windows(2) {
        let segment = difference(pair[1], pair[0]);
        let n = length(segment) as f32;
        let dir = unit(segment);
        let along = dot(difference(position, pair[0]), dir).clamp(0., n);
        let nearest = offset(pair[0], dir, along);
        let error = length(difference(position, nearest)) as f32;
        if error < result.distance {
            result.distance = error;
            result.traveled = result.total + along;
            result.direction = dir;
            result.nearest = nearest;
        }
        result.total += n;
    }
    result
}

fn at(path: &[Point], mut distance: f32) -> Point {
    for pair in path.windows(2) {
        let delta = difference(pair[1], pair[0]);
        let n = length(delta) as f32;
        if distance <= n && n > 0. {
            return offset(pair[0], delta, distance / n);
        }
        distance -= n;
    }
    path[path.len() - 1]
}

pub(super) enum Steering {
    Stop,
    Face(Point),
    Replan,
    Arrive(Point),
}

/// 0x413850. Compare a probe three grid cells ahead with the closest
/// segment. If it misses the corridor, aim three cells along the path.
pub(super) fn follow(path: &[Point], body: ContactBody, tracking: Option<Point>) -> Steering {
    if path.len() < 2
        || tracking.is_some_and(|target| length(difference(target, body.position)) < 12.)
    {
        return Steering::Stop;
    }
    let look = project(path, offset(body.position, body.forward, 36.));
    if look.distance < 6. && dot(look.direction, body.forward) > 0.5 {
        return Steering::Face(body.forward);
    }
    let here = project(path, body.position);
    if here.traveled + 36. < here.total {
        return Steering::Face(unit(difference(
            at(path, here.traveled + 36.),
            body.position,
        )));
    }
    if tracking.is_some() {
        return Steering::Replan;
    }
    let end = path[path.len() - 1];
    let before = path[path.len() - 2];
    let last = difference(end, before);
    let distance = length(last) as f32;
    if distance < 0.00005
        || dot(difference(body.position, before), last) / distance > distance - 0.1
    {
        Steering::Arrive(end)
    } else {
        Steering::Face(unit(difference(end, body.position)))
    }
}

/// 0x414350 retries a blocked step at the forward projection. It can
/// bring an enemy back to its route after a corner, never backtrack.
pub(super) fn corrected(path: &[Point], from: Point, to: Point, heading: Point) -> Option<Point> {
    if path.len() < 2 {
        return None;
    }
    let p = project(path, to);
    let delta = difference(p.nearest, from);
    (length(delta) > 0.05 && dot(delta, heading) > 0. && p.distance < 12.).then_some(p.nearest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    #[ignore = "requires pal3_encounter_route.py and PAL3_SETTLEMENT_ROUTES"]
    fn native_field_route_choices() {
        #[derive(Deserialize)]
        struct Probe {
            name: String,
            cells: Vec<String>,
            start: Cell,
            goal: Cell,
            route: Vec<Cell>,
        }
        #[derive(Deserialize)]
        struct Dump {
            cases: Vec<Probe>,
        }
        let path = std::path::PathBuf::from(std::env::var_os("PAL3_SETTLEMENT_ROUTES").unwrap())
            .with_file_name("pursuit_routes.json");
        let data: Dump = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(data.cases.len(), 7);
        for p in data.cases {
            let path = find(p.start, p.goal, |x, z| {
                let raw = p.cells.get(z as usize)?.as_bytes().get(x as usize)? - b'0';
                Some((raw, raw > 1, 0.))
            });
            assert_eq!(path, p.route, "{}", p.name);
        }
    }
}
