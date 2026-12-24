//! Measures how well similar events are found, without anybody naming people. Who is
//! seen by one camera and within a minute by another is often the same person, in the
//! same clothes. So for each event the others from other cameras are put in order, and
//! those from the same time should come first. In a full house they are often other
//! people, so only the comparison with chance and between two ways says something.
//! Prints only numbers.
//!
//!     alike_quality EVENTS_DB [SECONDS]

use std::collections::BTreeMap;

use rusqlite::{Connection, OpenFlags};

type Problem = Box<dyn std::error::Error>;

/// So many somebody looks at before saying what fits.
const SHOWN: usize = 12;
/// Among more at the same time nobody knows who is who.
const CROWD: usize = 12;

#[derive(Default)]
struct Seen {
    camera: String,
    start: i64,
    last: i64,
    looks: Vec<Vec<f32>>,
    /// From head to foot, by the model for people.
    figures: Vec<Vec<f32>>,
}

/// What is looked for: how it looks, and the figure.
type Question = (Vec<f32>, Vec<f32>);

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn middle(all: &[Vec<f32>]) -> Vec<f32> {
    let mut sum = vec![0.0_f32; all.first().map_or(0, Vec::len)];
    for v in all {
        sum.iter_mut().zip(v).for_each(|(s, x)| *s += x);
    }
    let length = dot(&sum, &sum).sqrt().max(1e-9);
    sum.iter().map(|s| s / length).collect()
}

struct Home {
    all: Vec<Seen>,
    near: i64,
    /// How much the figure counts, and how alike strangers are.
    figure: f32,
    strangers: f32,
}

/// The same as the search of the program.
fn best(question: &[f32], looks: &[Vec<f32>]) -> Option<f32> {
    let looks = looks.iter().map(|l| dot(question, l));
    looks.max_by(f32::total_cmp)
}

impl Home {
    fn together(&self, a: &Seen, b: &Seen) -> bool {
        b.start <= a.last + self.near && b.last >= a.start - self.near
    }

    /// How alike the looks and the figures of people on different cameras are: the
    /// average and how much it varies.
    fn usual(&self, of: impl Fn(&Seen) -> &Vec<Vec<f32>>) -> (f32, f32) {
        let (mut sum, mut squares, mut count) = (0.0_f64, 0.0_f64, 0.0_f64);
        for q in self.all.iter().filter(|q| !of(q).is_empty()) {
            let question = middle(of(q));
            for e in self.all.iter().filter(|e| e.camera != q.camera) {
                if let Some(score) = best(&question, of(e)).map(f64::from) {
                    sum += score;
                    squares += score * score;
                    count += 1.0;
                }
            }
        }
        let average = sum / count;
        let varies = (squares / count - average * average).max(0.0).sqrt();
        (average as f32, varies as f32)
    }

    fn question(&self, of: &Seen) -> Question {
        (middle(&of.looks), middle(&of.figures))
    }

    /// Events of other cameras, the most similar first.
    fn order(&self, camera: &str, (looks, figure): &Question) -> Vec<usize> {
        let best = |e: &Seen| {
            let look = best(looks, &e.looks).unwrap_or(f32::MIN);
            if figure.is_empty() {
                return look;
            }
            let figure = best(figure, &e.figures).unwrap_or(self.strangers);
            look + self.figure * (figure - self.strangers)
        };
        let others = self.all.iter().enumerate();
        let others = others.filter(|(_, e)| e.camera != camera);
        let mut list: Vec<_> = others.map(|(i, e)| (best(e), i)).collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0));
        list.into_iter().map(|l| l.1).collect()
    }

    /// Average precision: 1 if all that are right come first. `None` if none is.
    fn precision(&self, of: &Seen, list: &[usize]) -> Option<f32> {
        let (mut found, mut sum) = (0.0_f32, 0.0_f32);
        for (rank, i) in list.iter().enumerate() {
            if self.together(of, &self.all[*i]) {
                found += 1.0;
                sum += found / (rank + 1) as f32;
            }
        }
        (found > 0.0).then_some(sum / found)
    }

    fn plain(&self) {
        let (mut sum, mut chance, mut asked) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut shown = 0.0_f32;
        for q in &self.all {
            let list = self.order(&q.camera, &self.question(q));
            let right = |i: &&usize| self.together(q, &self.all[**i]);
            let rights = list.iter().filter(right).count();
            if rights > CROWD {
                continue;
            }
            if let Some(precision) = self.precision(q, &list) {
                sum += precision;
                shown += f32::from(u8::from(list.iter().take(SHOWN).any(|i| right(&i))));
                chance += rights as f32 / list.len() as f32;
                asked += 1.0;
            }
        }
        println!(
            "one example, figure {:.2}: precision {:.2} %, one of {SHOWN} right {:.1} %, \
             chance {:.1} %, {asked} questions",
            self.figure,
            100.0 * sum / asked,
            100.0 * shown / asked,
            100.0 * chance / asked
        );
    }

    /// Somebody says of the first ones what fits and what does not, and asks again.
    /// Only what was not shown yet counts.
    fn refined(&self, against: f32) {
        let (mut before, mut after, mut asked) = (0.0_f32, 0.0_f32, 0.0_f32);
        for q in &self.all {
            let own = self.question(q);
            let first = self.order(&q.camera, &own);
            let (shown, rest) = first.split_at(SHOWN.min(first.len()));
            let (yes, no): (Vec<usize>, Vec<usize>) =
                shown.iter().partition(|i| self.together(q, &self.all[**i]));
            let Some(precision) = self.precision(q, rest).filter(|_| !yes.is_empty()) else {
                continue;
            };
            let between = |own: Vec<f32>, of: &dyn Fn(&Seen) -> &Vec<Vec<f32>>| {
                let looks = |ids: &[usize]| -> Vec<_> {
                    let there = ids.iter().map(|i| of(&self.all[*i]));
                    there.filter(|l| !l.is_empty()).map(|l| middle(l)).collect()
                };
                let mut good = looks(&yes);
                good.extend((!own.is_empty()).then_some(own));
                let mut question = middle(&good);
                let bad = looks(&no);
                if !bad.is_empty() {
                    let pairs = question.iter_mut().zip(middle(&bad));
                    pairs.for_each(|(q, b)| *q -= against * b);
                }
                if question.is_empty() {
                    question
                } else {
                    middle(&[question])
                }
            };
            let question = (
                between(own.0, &|e| &e.looks),
                between(own.1, &|e| &e.figures),
            );
            let mut second = self.order(&q.camera, &question);
            second.retain(|i| !shown.contains(i));
            before += precision;
            after += self.precision(q, &second).unwrap_or_default();
            asked += 1.0;
        }
        println!(
            "told what fits, {against} against the others: {:.1} % -> {:.1} %, {asked} questions",
            100.0 * before / asked,
            100.0 * after / asked
        );
    }
}

fn main() -> Result<(), Problem> {
    let mut words = std::env::args().skip(1);
    let path = words.next().ok_or("EVENTS_DB [SECONDS]")?;
    let near = words.next().map_or(Ok(60), |s| s.parse::<i64>())? * 1000;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = db.prepare(
        "SELECT e.id, e.camera, e.start_ms, e.last_ms, v.data FROM event e \
         JOIN vector v ON v.event = e.id WHERE NOT v.scene AND e.object = 'person'",
    )?;
    let mut rows = statement.query([])?;
    let mut all: BTreeMap<i64, Seen> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let seen = all.entry(row.get(0)?).or_default();
        (seen.camera, seen.start, seen.last) = (row.get(1)?, row.get(2)?, row.get(3)?);
        let data: Vec<u8> = row.get(4)?;
        // The scale does not matter for a direction.
        let numbers = data.iter().skip(4).map(|n| f32::from(*n as i8));
        seen.looks.push(middle(&[numbers.collect()]));
    }
    // Older databases know nothing of figures.
    if let Ok(mut statement) = db.prepare("SELECT event, data FROM figure") {
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let data: Vec<u8> = row.get(1)?;
            let numbers = data.iter().skip(4).map(|n| f32::from(*n as i8));
            if let Some(seen) = all.get_mut(&row.get(0)?) {
                seen.figures.push(middle(&[numbers.collect()]));
            }
        }
    }
    let mut home = Home {
        all: all.into_values().collect(),
        near,
        figure: 0.0,
        strangers: 0.0,
    };
    let with = home.all.iter().filter(|s| !s.figures.is_empty()).count();
    println!("{} events, {with} of them with a figure", home.all.len());
    let mut weights = vec![0.0];
    if with > 0 {
        let (looks, figures) = (home.usual(|s| &s.looks), home.usual(|s| &s.figures));
        let both = looks.1 / figures.1;
        println!("two people look alike by {looks:.3?}, their figures by {figures:.3?}");
        println!("both count the same if the figure counts {both:.2}");
        home.strangers = figures.0;
        weights.extend([0.5 * both, both, 2.0 * both, 100.0]);
    }
    for weight in weights {
        home.figure = weight;
        home.plain();
        for against in [0.0, 0.3, 0.5, 0.8] {
            home.refined(against);
        }
    }
    Ok(())
}
