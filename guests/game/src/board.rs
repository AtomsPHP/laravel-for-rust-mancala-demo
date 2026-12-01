//! Mancala rules adapted from the Atoms contributors' MIT-licensed demo.
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Board {
    pub pits: Vec<u8>,
    pub stores: [u8; 2],
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Drop {
    Pit { index: usize },
    Store { player: usize },
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Capture {
    pit: usize,
    opposite: usize,
    stones: u8,
}

#[derive(Debug, Serialize)]
pub struct Move {
    pub actor: usize,
    pub source_pit: usize,
    pub path: Vec<Drop>,
    pub capture: Option<Capture>,
    pub extra_turn: bool,
    #[serde(skip)]
    pub winner: Option<i8>,
}

impl Board {
    pub fn opening() -> Self {
        Self {
            pits: vec![4; 12],
            stores: [0; 2],
        }
    }

    pub fn play(&mut self, seat: usize, pit: i64) -> Result<Move, &'static str> {
        if !(0..12).contains(&pit) || pit as usize / 6 != seat {
            return Err("pit_not_owned");
        }
        let source_pit = pit as usize;
        let stones = std::mem::take(&mut self.pits[source_pit]);
        if stones == 0 {
            return Err("pit_empty");
        }

        let mut position = source_pit + usize::from(source_pit >= 6);
        let mut path = Vec::with_capacity(stones.into());
        let store = 6 + seat * 7;
        for _ in 0..stones {
            position = (position + 1) % 14;
            if position == 6 + (1 - seat) * 7 {
                position = (position + 1) % 14;
            }
            path.push(if position == store {
                self.stores[seat] += 1;
                Drop::Store { player: seat }
            } else {
                let index = position - usize::from(position > 6);
                self.pits[index] += 1;
                Drop::Pit { index }
            });
        }

        let capture = match path.last() {
            Some(&Drop::Pit { index })
                if index / 6 == seat && self.pits[index] == 1 && self.pits[11 - index] > 0 =>
            {
                let opposite = 11 - index;
                let stones = 1 + std::mem::take(&mut self.pits[opposite]);
                self.pits[index] = 0;
                self.stores[seat] += stones;
                Some(Capture {
                    pit: index,
                    opposite,
                    stones,
                })
            }
            _ => None,
        };
        let finished = self
            .pits
            .chunks_exact(6)
            .any(|side| side.iter().all(|&n| n == 0));
        let winner = finished.then(|| {
            for (i, stones) in self.pits.iter_mut().enumerate() {
                self.stores[i / 6] += std::mem::take(stones);
            }
            match self.stores[0].cmp(&self.stores[1]) {
                std::cmp::Ordering::Greater => 0,
                std::cmp::Ordering::Less => 1,
                std::cmp::Ordering::Equal => -1,
            }
        });
        Ok(Move {
            actor: seat,
            source_pit,
            path,
            capture,
            extra_turn: !finished && position == store,
            winner,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_extra_turn_and_rejected_pits() {
        let mut board = Board::opening();
        let moved = board.play(0, 2).unwrap();
        assert_eq!(
            moved.path,
            vec![
                Drop::Pit { index: 3 },
                Drop::Pit { index: 4 },
                Drop::Pit { index: 5 },
                Drop::Store { player: 0 }
            ]
        );
        assert!(moved.extra_turn);
        assert_eq!(board.pits, [4, 4, 0, 5, 5, 5, 4, 4, 4, 4, 4, 4]);
        for pit in [-1, 6, 12, i64::MAX] {
            assert_eq!(board.play(0, pit).unwrap_err(), "pit_not_owned");
        }
        assert_eq!(board.play(0, 2).unwrap_err(), "pit_empty");
    }

    #[test]
    fn wrap_skips_opposing_store_on_each_side() {
        for seat in 0..2 {
            let mut board = Board::opening();
            board.pits[seat * 6 + 5] = 15;
            let moved = board.play(seat, (seat * 6 + 5) as i64).unwrap();
            assert_eq!(moved.path.len(), 15);
            assert_eq!(moved.path[0], Drop::Store { player: seat });
            assert_eq!(moved.path[13], Drop::Store { player: seat });
            assert_eq!(board.stores[1 - seat], 0);
        }
    }

    #[test]
    fn capture_then_sweep_and_score_both_winners_and_draw() {
        for (stores, expected) in [([20, 20], 0), ([18, 22], 1), ([19, 21], -1)] {
            let mut board = Board {
                pits: vec![0, 1, 0, 0, 0, 0, 0, 0, 1, 2, 0, 0],
                stores,
            };
            let moved = board.play(0, 1).unwrap();
            assert_eq!(
                moved.capture,
                Some(Capture {
                    pit: 2,
                    opposite: 9,
                    stones: 3
                })
            );
            assert_eq!(moved.winner, Some(expected));
            assert_eq!(board.pits, [0; 12]);
            assert_eq!(board.stores, [stores[0] + 3, stores[1] + 1]);
            assert!(!moved.extra_turn);
        }
    }
}
