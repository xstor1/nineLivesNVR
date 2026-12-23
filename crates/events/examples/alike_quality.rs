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
}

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
}

impl Home {
    fn together(&self, a: &Seen, b: &Seen) -> bool {
        b.start <= a.last + self.near && b.last >= a.start - self.near
    }

    /// Events of other cameras, the most similar first.
    fn order(&self, camera: &str, question: &[f32]) -> Vec<usize> {
        let best = |e: &Seen| {
            let looks = e.looks.iter().map(|l| dot(question, l));
            looks.fold(f32::MIN, f32::max)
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
        (found > 0.0).then(|| sum / found)
    }

    fn plain(&self) {
        let (mut sum, mut chance, mut asked) = (0.0_f32, 0.0_f32, 0.0_f32);
        for q in &self.all {
            let list = self.order(&q.camera, &middle(&q.looks));
            let right = |i: &&usize| self.together(q, &self.all[**i]);
            let rights = list.iter().filter(right).count();
            if rights > CROWD {
                continue;
            }
            if let Some(precision) = self.precision(q, &list) {
                sum += precision;
                chance += rights as f32 / list.len() as f32;
                asked += 1.0;
            }
        }
        println!(
            "one example: precision {:.1} %, chance {:.1} %, {asked} questions",
            100.0 * sum / asked,
            100.0 * chance / asked
        );
    }

    /// Somebody says of the first ones what fits and what does not, and asks again.
    /// Only what was not shown yet counts.
    fn refined(&self, against: f32) {
        let (mut before, mut after, mut asked) = (0.0_f32, 0.0_f32, 0.0_f32);
        for q in &self.all {
            let own = middle(&q.looks);
            let first = self.order(&q.camera, &own);
            let (shown, rest) = first.split_at(SHOWN.min(first.len()));
            let (yes, no): (Vec<usize>, Vec<usize>) =
                shown.iter().partition(|i| self.together(q, &self.all[**i]));
            let Some(precision) = self.precision(q, rest).filter(|_| !yes.is_empty()) else {
                continue;
            };
            let looks = |of: &[usize]| -> Vec<_> {
                of.iter().map(|i| middle(&self.all[*i].looks)).collect()
            };
            let mut good = looks(&yes);
            good.push(own);
            let mut question = middle(&good);
            if !no.is_empty() {
                let bad = middle(&looks(&no));
                let pairs = question.iter_mut().zip(&bad);
                pairs.for_each(|(q, b)| *q -= against * b);
            }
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
    let home = Home {
        all: all.into_values().collect(),
        near,
    };
    println!("{} events", home.all.len());
    home.plain();
    for against in [0.0, 0.3, 0.5, 0.8] {
        home.refined(against);
    }
    Ok(())
}
