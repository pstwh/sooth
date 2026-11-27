pub type Point = (f64, f64);

const STUB: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    fn vector(self) -> (f64, f64) {
        match self {
            Dir::Left => (-1.0, 0.0),
            Dir::Right => (1.0, 0.0),
            Dir::Up => (0.0, -1.0),
            Dir::Down => (0.0, 1.0),
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Dir::Left | Dir::Right)
    }

    fn opposite(self) -> Dir {
        match self {
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
        }
    }
}

pub fn side_of(point: Point, bounds: (f64, f64, f64, f64)) -> Dir {
    let (x1, y1, x2, y2) = bounds;
    let distances = [
        ((point.0 - x1).abs(), Dir::Left),
        ((x2 - point.0).abs(), Dir::Right),
        ((point.1 - y1).abs(), Dir::Up),
        ((y2 - point.1).abs(), Dir::Down),
    ];
    distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, dir)| dir)
        .unwrap_or(Dir::Right)
}

fn toward(from: Point, to: Point) -> Dir {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { Dir::Right } else { Dir::Left }
    } else if dy >= 0.0 {
        Dir::Down
    } else {
        Dir::Up
    }
}

fn step(point: Point, dir: Dir, distance: f64) -> Point {
    let (vx, vy) = dir.vector();
    (point.0 + vx * distance, point.1 + vy * distance)
}

fn ahead(from: Point, dir: Dir, to: Point) -> bool {
    let (vx, vy) = dir.vector();
    (to.0 - from.0) * vx + (to.1 - from.1) * vy > 0.0
}

fn simplify(points: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    for p in points {
        if out
            .last()
            .is_some_and(|l| (l.0 - p.0).abs() < 1e-6 && (l.1 - p.1).abs() < 1e-6)
        {
            continue;
        }
        out.push(p);
    }
    let mut index = 1;
    while index + 1 < out.len() {
        let (a, b, c) = (out[index - 1], out[index], out[index + 1]);
        let collinear = ((a.0 - b.0).abs() < 1e-6 && (b.0 - c.0).abs() < 1e-6)
            || ((a.1 - b.1).abs() < 1e-6 && (b.1 - c.1).abs() < 1e-6);
        if collinear {
            out.remove(index);
        } else {
            index += 1;
        }
    }
    out
}

pub fn route(start: Point, start_dir: Option<Dir>, end: Point, end_dir: Option<Dir>) -> Vec<Point> {
    let start_dir = start_dir.unwrap_or_else(|| toward(start, end));
    let end_dir = end_dir.unwrap_or_else(|| {
        let first = toward(start, end);
        if first.horizontal() {
            if end.0 >= start.0 { Dir::Left } else { Dir::Right }
        } else if end.1 >= start.1 {
            Dir::Up
        } else {
            Dir::Down
        }
    });
    let s = step(start, start_dir, STUB);
    let e = step(end, end_dir, STUB);
    let middle: Vec<Point> = match (start_dir.horizontal(), end_dir.horizontal()) {
        (true, true) => {
            if ahead(start, start_dir, end) && end_dir == start_dir.opposite() {
                let mx = (start.0 + end.0) / 2.0;
                vec![(mx, start.1), (mx, end.1)]
            } else {
                let my = (start.1 + end.1) / 2.0;
                vec![s, (s.0, my), (e.0, my), e]
            }
        }
        (false, false) => {
            if ahead(start, start_dir, end) && end_dir == start_dir.opposite() {
                let my = (start.1 + end.1) / 2.0;
                vec![(start.0, my), (end.0, my)]
            } else {
                let mx = (start.0 + end.0) / 2.0;
                vec![s, (mx, s.1), (mx, e.1), e]
            }
        }
        (true, false) => {
            let corner = (end.0, start.1);
            if ahead(start, start_dir, corner) && ahead(end, end_dir, corner) {
                vec![corner]
            } else {
                vec![s, (s.0, e.1), e]
            }
        }
        (false, true) => {
            let corner = (start.0, end.1);
            if ahead(start, start_dir, corner) && ahead(end, end_dir, corner) {
                vec![corner]
            } else {
                vec![s, (e.0, s.1), e]
            }
        }
    };
    let mut points = vec![start];
    points.extend(middle);
    points.push(end);
    simplify(points)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orthogonal(points: &[Point]) -> bool {
        points
            .windows(2)
            .all(|w| (w[0].0 - w[1].0).abs() < 1e-6 || (w[0].1 - w[1].1).abs() < 1e-6)
    }

    #[test]
    fn routes_side_to_side_with_a_middle_bend() {
        let points = route((0.0, 0.0), Some(Dir::Right), (200.0, 100.0), Some(Dir::Left));
        assert_eq!(points, vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (200.0, 100.0)]);
    }

    #[test]
    fn routes_side_to_top_with_one_corner() {
        let points = route((0.0, 0.0), Some(Dir::Right), (200.0, 100.0), Some(Dir::Up));
        assert_eq!(points, vec![(0.0, 0.0), (200.0, 0.0), (200.0, 100.0)]);
    }

    #[test]
    fn straight_when_aligned() {
        let points = route((0.0, 50.0), Some(Dir::Right), (200.0, 50.0), Some(Dir::Left));
        assert_eq!(points, vec![(0.0, 50.0), (200.0, 50.0)]);
    }

    #[test]
    fn detours_when_pointing_away() {
        let points = route((0.0, 0.0), Some(Dir::Left), (200.0, 100.0), Some(Dir::Left));
        assert!(orthogonal(&points));
        assert_eq!(points.first(), Some(&(0.0, 0.0)));
        assert_eq!(points.last(), Some(&(200.0, 100.0)));
        assert!(points.len() > 3);
    }

    #[test]
    fn unbound_ends_are_orthogonal() {
        let points = route((10.0, 10.0), None, (-90.0, 240.0), None);
        assert!(orthogonal(&points));
    }

    #[test]
    fn finds_nearest_side() {
        assert_eq!(side_of((100.0, 30.0), (0.0, 0.0, 100.0, 60.0)), Dir::Right);
        assert_eq!(side_of((50.0, 0.0), (0.0, 0.0, 100.0, 60.0)), Dir::Up);
    }
}
