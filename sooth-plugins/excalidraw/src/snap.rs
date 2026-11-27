pub type Bounds = (f64, f64, f64, f64);

#[derive(Clone, Debug, PartialEq)]
pub enum Guide {
    Line {
        from: (f64, f64),
        to: (f64, f64),
        marks: Vec<(f64, f64)>,
    },
    Gap {
        from: (f64, f64),
        to: (f64, f64),
        value: f64,
    },
}

#[derive(Debug, Default, PartialEq)]
pub struct Snap {
    pub dx: f64,
    pub dy: f64,
    pub guides: Vec<Guide>,
}

#[derive(Clone, Copy)]
struct Span {
    a1: f64,
    a2: f64,
    b1: f64,
    b2: f64,
}

impl Span {
    fn center(&self) -> f64 {
        (self.a1 + self.a2) / 2.0
    }

    fn points(&self) -> [f64; 3] {
        [self.a1, self.center(), self.a2]
    }

    fn overlaps_cross(&self, other: &Span) -> bool {
        self.b1 < other.b2 && other.b1 < self.b2
    }
}

fn span(bounds: Bounds, horizontal: bool) -> Span {
    let (x1, y1, x2, y2) = bounds;
    if horizontal {
        Span {
            a1: x1,
            a2: x2,
            b1: y1,
            b2: y2,
        }
    } else {
        Span {
            a1: y1,
            a2: y2,
            b1: x1,
            b2: x2,
        }
    }
}

fn point(a: f64, b: f64, horizontal: bool) -> (f64, f64) {
    if horizontal { (a, b) } else { (b, a) }
}

enum Candidate {
    Align,
    Gap { gap: f64, reference: (f64, f64, f64) },
}

fn best_offset(moving: Span, others: &[Span], threshold: f64) -> Option<(f64, Candidate)> {
    let mut best: Option<(f64, Candidate)> = None;
    let mut consider = |offset: f64, candidate: Candidate| {
        if offset.abs() <= threshold && best.as_ref().is_none_or(|(b, _)| offset.abs() < b.abs() - 1e-9) {
            best = Some((offset, candidate));
        }
    };
    for other in others {
        for target in other.points() {
            for source in moving.points() {
                consider(target - source, Candidate::Align);
            }
        }
    }
    let width = moving.a2 - moving.a1;
    let neighbors: Vec<&Span> = others.iter().filter(|o| o.overlaps_cross(&moving)).collect();
    for first in &neighbors {
        for second in &neighbors {
            if second.a1 < first.a2 {
                continue;
            }
            let gap = second.a1 - first.a2;
            if gap <= 0.0 {
                continue;
            }
            let reference = (
                first.a2,
                second.a1,
                (first.b1.max(second.b1) + first.b2.min(second.b2)) / 2.0,
            );
            consider(second.a2 + gap - moving.a1, Candidate::Gap { gap, reference });
            consider(first.a1 - gap - moving.a2, Candidate::Gap { gap, reference });
        }
        for second in &neighbors {
            let room = second.a1 - first.a2;
            if room <= width {
                continue;
            }
            let gap = (room - width) / 2.0;
            let target = first.a2 + gap;
            consider(
                target - moving.a1,
                Candidate::Gap {
                    gap,
                    reference: (f64::NAN, f64::NAN, f64::NAN),
                },
            );
        }
    }
    best
}

fn alignment_guides(moving: Span, others: &[Span], horizontal: bool) -> Vec<Guide> {
    let mut guides = Vec::new();
    for value in moving.points() {
        let matches: Vec<&Span> = others
            .iter()
            .filter(|o| o.points().iter().any(|p| (p - value).abs() < 0.5))
            .collect();
        if matches.is_empty() {
            continue;
        }
        let b1 = matches.iter().map(|o| o.b1).fold(moving.b1, f64::min);
        let b2 = matches.iter().map(|o| o.b2).fold(moving.b2, f64::max);
        let mut marks = vec![point(value, moving.b1, horizontal), point(value, moving.b2, horizontal)];
        for other in matches {
            marks.push(point(value, other.b1, horizontal));
            marks.push(point(value, other.b2, horizontal));
        }
        guides.push(Guide::Line {
            from: point(value, b1, horizontal),
            to: point(value, b2, horizontal),
            marks,
        });
    }
    guides
}

fn gap_guides(moving: Span, others: &[Span], gap: f64, reference: (f64, f64, f64), horizontal: bool) -> Vec<Guide> {
    let mut guides = Vec::new();
    let neighbors: Vec<&Span> = others.iter().filter(|o| o.overlaps_cross(&moving)).collect();
    let cross = |other: &Span| (moving.b1.max(other.b1) + moving.b2.min(other.b2)) / 2.0;
    for other in &neighbors {
        if (moving.a1 - other.a2 - gap).abs() < 0.5 {
            guides.push(Guide::Gap {
                from: point(other.a2, cross(other), horizontal),
                to: point(moving.a1, cross(other), horizontal),
                value: gap,
            });
        }
        if (other.a1 - moving.a2 - gap).abs() < 0.5 {
            guides.push(Guide::Gap {
                from: point(moving.a2, cross(other), horizontal),
                to: point(other.a1, cross(other), horizontal),
                value: gap,
            });
        }
    }
    if reference.0.is_finite() {
        guides.push(Guide::Gap {
            from: point(reference.0, reference.2, horizontal),
            to: point(reference.1, reference.2, horizontal),
            value: gap,
        });
    }
    guides
}

fn axis_offset(moving: Bounds, others: &[Bounds], threshold: f64, horizontal: bool) -> (f64, Option<Candidate>) {
    let moving_span = span(moving, horizontal);
    let other_spans: Vec<Span> = others.iter().map(|b| span(*b, horizontal)).collect();
    match best_offset(moving_span, &other_spans, threshold) {
        Some((offset, candidate)) => (offset, Some(candidate)),
        None => (0.0, None),
    }
}

fn axis_guides(moving: Bounds, others: &[Bounds], candidate: Candidate, horizontal: bool) -> Vec<Guide> {
    let moving_span = span(moving, horizontal);
    let other_spans: Vec<Span> = others.iter().map(|b| span(*b, horizontal)).collect();
    match candidate {
        Candidate::Align => alignment_guides(moving_span, &other_spans, horizontal),
        Candidate::Gap { gap, reference } => gap_guides(moving_span, &other_spans, gap, reference, horizontal),
    }
}

fn shift(bounds: Bounds, dx: f64, dy: f64) -> Bounds {
    (bounds.0 + dx, bounds.1 + dy, bounds.2 + dx, bounds.3 + dy)
}

pub fn snap_move(moving: Bounds, others: &[Bounds], threshold: f64) -> Snap {
    let (dx, horizontal) = axis_offset(moving, others, threshold, true);
    let (dy, vertical) = axis_offset(shift(moving, dx, 0.0), others, threshold, false);
    let placed = shift(moving, dx, dy);
    let mut guides = Vec::new();
    if let Some(candidate) = horizontal {
        guides.extend(axis_guides(placed, others, candidate, true));
    }
    if let Some(candidate) = vertical {
        guides.extend(axis_guides(placed, others, candidate, false));
    }
    Snap { dx, dy, guides }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_left_edges_and_centers() {
        let others = [(0.0, 0.0, 200.0, 100.0)];
        let snap = snap_move((4.0, 300.0, 204.0, 400.0), &others, 6.0);
        assert_eq!(snap.dx, -4.0);
        assert!(
            snap.guides
                .iter()
                .any(|g| matches!(g, Guide::Line { from, to, .. } if from.0 == 0.0 && to.0 == 0.0))
        );
        let centered = snap_move((53.0, 300.0, 153.0, 400.0), &others, 6.0);
        assert_eq!(centered.dx, -3.0);
    }

    #[test]
    fn ignores_far_elements() {
        let snap = snap_move((40.0, 300.0, 140.0, 400.0), &[(0.0, 0.0, 200.0, 100.0)], 6.0);
        assert_eq!(snap, Snap::default());
    }

    #[test]
    fn repeats_the_gap_of_a_stack() {
        let others = [(0.0, 0.0, 200.0, 100.0), (0.0, 130.0, 200.0, 230.0)];
        let snap = snap_move((0.0, 263.0, 200.0, 363.0), &others, 6.0);
        assert_eq!(snap.dy, -3.0);
        let gaps = snap
            .guides
            .iter()
            .filter(|g| matches!(g, Guide::Gap { value, .. } if *value == 30.0))
            .count();
        assert_eq!(gaps, 2);
    }

    #[test]
    fn centers_between_two_neighbors() {
        let others = [(0.0, 0.0, 100.0, 100.0), (300.0, 0.0, 400.0, 100.0)];
        let snap = snap_move((148.0, 0.0, 248.0, 100.0), &others, 6.0);
        assert_eq!(snap.dx, 2.0);
    }
}
