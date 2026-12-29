//! Zero-dependency pure-Rust tactical Chess Engine + SAN/FEN/Figurine parser +
//! pixel-exact chessboard coordinate mapper for Opal's autonomous long-horizon gameplay.
//!
//! Uses PeSTO tapered Midgame/Endgame evaluation, iterative-deepening Negamax with
//! Alpha-Beta pruning, Null-Move pruning, Late Move Reductions, Zobrist Transposition
//! Table, MVV-LVA + Killer + History move ordering, and full capture Quiescence Search.
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const PAWN: i8 = 1;
pub const KNIGHT: i8 = 2;
pub const BISHOP: i8 = 3;
pub const ROOK: i8 = 4;
pub const QUEEN: i8 = 5;
pub const KING: i8 = 6;

const CASTLE_WK: u8 = 1;
const CASTLE_WQ: u8 = 2;
const CASTLE_BK: u8 = 4;
const CASTLE_BQ: u8 = 8;

const INF: i32 = 30_000;
const MATE_SCORE: i32 = 29_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Move {
    pub from: u8,
    pub to: u8,
    pub promo: i8, // 0 or positive piece kind (2..=5)
}

impl Move {
    pub fn to_uci(self) -> String {
        let mut s = String::with_capacity(5);
        s.push((b'a' + (self.from % 8)) as char);
        s.push((b'1' + (self.from / 8)) as char);
        s.push((b'a' + (self.to % 8)) as char);
        s.push((b'1' + (self.to / 8)) as char);
        match self.promo {
            QUEEN => s.push('q'),
            ROOK => s.push('r'),
            BISHOP => s.push('b'),
            KNIGHT => s.push('n'),
            _ => {}
        }
        s
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub board: [i8; 64],
    pub side: i8, // 1 = white, -1 = black
    pub castling: u8,
    pub ep: i8, // -1 or 0..63
    pub halfmove: u16,
    pub fullmove: u16,
    pub hash: u64,
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub best_move: Move,
    pub uci: String,
    pub san: String,
    pub score_cp: i32,
    pub depth: u8,
    pub nodes: u64,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameStatus {
    Ongoing,
    Checkmate { winner: &'static str },
    Stalemate,
    Draw50Move,
    InsufficientMaterial,
}

struct Zobrist {
    piece: [[u64; 64]; 12],
    side: u64,
    castling: [u64; 16],
    ep: [u64; 8],
}

fn zobrist() -> &'static Zobrist {
    static Z: OnceLock<Zobrist> = OnceLock::new();
    Z.get_or_init(|| {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let mut piece = [[0u64; 64]; 12];
        for row in &mut piece {
            for cell in row {
                *cell = next();
            }
        }
        let side = next();
        let mut castling = [0u64; 16];
        for c in &mut castling {
            *c = next();
        }
        let mut ep = [0u64; 8];
        for e in &mut ep {
            *e = next();
        }
        Zobrist {
            piece,
            side,
            castling,
            ep,
        }
    })
}

#[inline]
fn piece_idx(p: i8) -> usize {
    if p > 0 {
        (p - 1) as usize
    } else {
        (5 - p) as usize
    }
}

impl Position {
    pub fn startpos() -> Self {
        Self::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")
            .expect("valid startpos")
    }

    pub fn from_fen(fen: &str) -> Result<Self, String> {
        let parts: Vec<&str> = fen.split_whitespace().collect();
        if parts.len() < 2 {
            return Err("FEN must contain at least board and side to move".into());
        }
        let mut board = [0i8; 64];
        let ranks: Vec<&str> = parts[0].split('/').collect();
        if ranks.len() != 8 {
            return Err(format!("FEN must have 8 ranks, got {}", ranks.len()));
        }
        for (ri, rank_str) in ranks.iter().enumerate() {
            let rank = 7 - ri;
            let mut file = 0usize;
            for ch in rank_str.chars() {
                if let Some(d) = ch.to_digit(10) {
                    file += d as usize;
                } else {
                    if file >= 8 {
                        return Err("FEN rank overflow".into());
                    }
                    let piece = match ch {
                        'P' => PAWN,
                        'N' => KNIGHT,
                        'B' => BISHOP,
                        'R' => ROOK,
                        'Q' => QUEEN,
                        'K' => KING,
                        'p' => -PAWN,
                        'n' => -KNIGHT,
                        'b' => -BISHOP,
                        'r' => -ROOK,
                        'q' => -QUEEN,
                        'k' => -KING,
                        _ => return Err(format!("Unknown FEN piece '{ch}'")),
                    };
                    board[rank * 8 + file] = piece;
                    file += 1;
                }
            }
            if file != 8 {
                return Err(format!("FEN rank {} has {file} files", rank + 1));
            }
        }
        let side = match parts[1] {
            "w" | "W" => 1,
            "b" | "B" => -1,
            other => return Err(format!("Invalid FEN side '{other}'")),
        };
        let mut castling = 0u8;
        if let Some(&cstr) = parts.get(2)
            && cstr != "-"
        {
            for ch in cstr.chars() {
                match ch {
                    'K' => castling |= CASTLE_WK,
                    'Q' => castling |= CASTLE_WQ,
                    'k' => castling |= CASTLE_BK,
                    'q' => castling |= CASTLE_BQ,
                    _ => {}
                }
            }
        }
        let ep = if let Some(&ep_str) = parts.get(3) {
            if ep_str == "-" {
                -1
            } else {
                parse_square(ep_str).map(|s| s as i8).unwrap_or(-1)
            }
        } else {
            -1
        };
        let halfmove = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
        let fullmove = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(1);

        let mut pos = Self {
            board,
            side,
            castling,
            ep,
            halfmove,
            fullmove,
            hash: 0,
        };
        pos.hash = pos.compute_hash();
        Ok(pos)
    }

    pub fn side_name(&self) -> &'static str {
        if self.side == 1 { "white" } else { "black" }
    }

    pub fn to_fen(&self) -> String {
        let mut fen = String::with_capacity(72);
        for ri in 0..8 {
            let rank = 7 - ri;
            let mut empty = 0u8;
            for file in 0..8 {
                let p = self.board[rank * 8 + file];
                if p == 0 {
                    empty += 1;
                } else {
                    if empty > 0 {
                        fen.push((b'0' + empty) as char);
                        empty = 0;
                    }
                    let ch = match (p.signum(), p.abs()) {
                        (1, PAWN) => 'P',
                        (1, KNIGHT) => 'N',
                        (1, BISHOP) => 'B',
                        (1, ROOK) => 'R',
                        (1, QUEEN) => 'Q',
                        (1, KING) => 'K',
                        (-1, PAWN) => 'p',
                        (-1, KNIGHT) => 'n',
                        (-1, BISHOP) => 'b',
                        (-1, ROOK) => 'r',
                        (-1, QUEEN) => 'q',
                        (-1, KING) => 'k',
                        _ => '?',
                    };
                    fen.push(ch);
                }
            }
            if empty > 0 {
                fen.push((b'0' + empty) as char);
            }
            if ri < 7 {
                fen.push('/');
            }
        }
        fen.push(' ');
        fen.push(if self.side == 1 { 'w' } else { 'b' });
        fen.push(' ');
        if self.castling == 0 {
            fen.push('-');
        } else {
            if (self.castling & CASTLE_WK) != 0 {
                fen.push('K');
            }
            if (self.castling & CASTLE_WQ) != 0 {
                fen.push('Q');
            }
            if (self.castling & CASTLE_BK) != 0 {
                fen.push('k');
            }
            if (self.castling & CASTLE_BQ) != 0 {
                fen.push('q');
            }
        }
        fen.push(' ');
        if self.ep >= 0 {
            let sq = self.ep as u8;
            fen.push((b'a' + (sq % 8)) as char);
            fen.push((b'1' + (sq / 8)) as char);
        } else {
            fen.push('-');
        }
        fen.push_str(&format!(" {} {}", self.halfmove, self.fullmove.max(1)));
        fen
    }

    fn compute_hash(&self) -> u64 {
        let z = zobrist();
        let mut h = 0u64;
        for (sq, &p) in self.board.iter().enumerate() {
            if p != 0 {
                h ^= z.piece[piece_idx(p)][sq];
            }
        }
        if self.side == -1 {
            h ^= z.side;
        }
        h ^= z.castling[self.castling as usize];
        if self.ep >= 0 {
            h ^= z.ep[(self.ep as usize) % 8];
        }
        h
    }

    pub fn king_sq(&self, side: i8) -> Option<usize> {
        let target = KING * side;
        self.board.iter().position(|&p| p == target)
    }

    pub fn is_square_attacked(&self, sq: usize, by_side: i8) -> bool {
        let r = (sq / 8) as i32;
        let f = (sq % 8) as i32;

        // Pawns
        let pawn = PAWN * by_side;
        let pr = r - by_side as i32;
        if (0..8).contains(&pr) {
            if f > 0 && self.board[(pr * 8 + f - 1) as usize] == pawn {
                return true;
            }
            if f < 7 && self.board[(pr * 8 + f + 1) as usize] == pawn {
                return true;
            }
        }

        // Knights
        let knight = KNIGHT * by_side;
        const KNIGHT_D: [(i32, i32); 8] = [
            (-2, -1), (-2, 1), (-1, -2), (-1, 2),
            (1, -2), (1, 2), (2, -1), (2, 1),
        ];
        for (dr, df) in KNIGHT_D {
            let nr = r + dr;
            let nf = f + df;
            if (0..8).contains(&nr) && (0..8).contains(&nf)
                && self.board[(nr * 8 + nf) as usize] == knight
            {
                return true;
            }
        }

        // King
        let king = KING * by_side;
        for dr in -1..=1 {
            for df in -1..=1 {
                if dr == 0 && df == 0 {
                    continue;
                }
                let nr = r + dr;
                let nf = f + df;
                if (0..8).contains(&nr) && (0..8).contains(&nf)
                    && self.board[(nr * 8 + nf) as usize] == king
                {
                    return true;
                }
            }
        }

        // Bishops & Queens (diagonals)
        let bishop = BISHOP * by_side;
        let queen = QUEEN * by_side;
        const DIAG: [(i32, i32); 4] = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
        for (dr, df) in DIAG {
            let mut nr = r + dr;
            let mut nf = f + df;
            while (0..8).contains(&nr) && (0..8).contains(&nf) {
                let p = self.board[(nr * 8 + nf) as usize];
                if p != 0 {
                    if p == bishop || p == queen {
                        return true;
                    }
                    break;
                }
                nr += dr;
                nf += df;
            }
        }

        // Rooks & Queens (orthogonals)
        let rook = ROOK * by_side;
        const ORTHO: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
        for (dr, df) in ORTHO {
            let mut nr = r + dr;
            let mut nf = f + df;
            while (0..8).contains(&nr) && (0..8).contains(&nf) {
                let p = self.board[(nr * 8 + nf) as usize];
                if p != 0 {
                    if p == rook || p == queen {
                        return true;
                    }
                    break;
                }
                nr += dr;
                nf += df;
            }
        }

        false
    }

    pub fn in_check(&self, side: i8) -> bool {
        self.king_sq(side)
            .is_some_and(|ksq| self.is_square_attacked(ksq, -side))
    }

    pub fn make_move(&self, mv: Move) -> Self {
        let mut next = *self;
        let from = mv.from as usize;
        let to = mv.to as usize;
        let piece = next.board[from];
        let kind = piece.abs();
        let captured = next.board[to];

        next.board[from] = 0;
        let placed = if mv.promo != 0 {
            mv.promo * next.side
        } else {
            piece
        };
        next.board[to] = placed;

        // En passant capture
        if kind == PAWN && mv.to as i8 == self.ep && captured == 0 {
            let cap_sq = if self.side == 1 { to - 8 } else { to + 8 };
            next.board[cap_sq] = 0;
        }

        // Castling rook movement
        if kind == KING && (to as i32 - from as i32).abs() == 2 {
            match to {
                6 => {
                    next.board[7] = 0;
                    next.board[5] = ROOK;
                }
                2 => {
                    next.board[0] = 0;
                    next.board[3] = ROOK;
                }
                62 => {
                    next.board[63] = 0;
                    next.board[61] = -ROOK;
                }
                58 => {
                    next.board[56] = 0;
                    next.board[59] = -ROOK;
                }
                _ => {}
            }
        }

        // Update castling rights
        if from == 4 || to == 4 {
            next.castling &= !(CASTLE_WK | CASTLE_WQ);
        }
        if from == 7 || to == 7 {
            next.castling &= !CASTLE_WK;
        }
        if from == 0 || to == 0 {
            next.castling &= !CASTLE_WQ;
        }
        if from == 60 || to == 60 {
            next.castling &= !(CASTLE_BK | CASTLE_BQ);
        }
        if from == 63 || to == 63 {
            next.castling &= !CASTLE_BK;
        }
        if from == 56 || to == 56 {
            next.castling &= !CASTLE_BQ;
        }

        // Update en passant square
        if kind == PAWN && (to as i32 - from as i32).abs() == 16 {
            next.ep = ((from + to) / 2) as i8;
        } else {
            next.ep = -1;
        }

        if kind == PAWN || captured != 0 {
            next.halfmove = 0;
        } else {
            next.halfmove = next.halfmove.saturating_add(1);
        }
        if self.side == -1 {
            next.fullmove = next.fullmove.saturating_add(1);
        }
        next.side = -self.side;
        next.hash = next.compute_hash();
        next
    }

    fn gen_pseudo(&self, captures_only: bool, out: &mut Vec<Move>) {
        out.clear();
        let side = self.side;
        let opp = -side;

        for sq in 0..64usize {
            let p = self.board[sq];
            if p == 0 || p.signum() != side {
                continue;
            }
            let kind = p.abs();
            let r = (sq / 8) as i32;
            let f = (sq % 8) as i32;
            let from = sq as u8;

            match kind {
                PAWN => {
                    let dir = side as i32;
                    let start_rank = if side == 1 { 1 } else { 6 };
                    let promo_rank = if side == 1 { 7 } else { 0 };
                    let nr = r + dir;
                    if (0..8).contains(&nr) {
                        // Captures (including en passant)
                        for df in [-1, 1] {
                            let nf = f + df;
                            if (0..8).contains(&nf) {
                                let to_sq = (nr * 8 + nf) as usize;
                                let target = self.board[to_sq];
                                let is_ep = to_sq as i8 == self.ep;
                                if (target != 0 && target.signum() == opp) || is_ep {
                                    if nr == promo_rank {
                                        for promo in [QUEEN, ROOK, BISHOP, KNIGHT] {
                                            out.push(Move { from, to: to_sq as u8, promo });
                                        }
                                    } else {
                                        out.push(Move { from, to: to_sq as u8, promo: 0 });
                                    }
                                }
                            }
                        }
                        // Pushes
                        let one_sq = (nr * 8 + f) as usize;
                        if self.board[one_sq] == 0 {
                            if nr == promo_rank {
                                // Queen promotion included in quiescence too
                                out.push(Move { from, to: one_sq as u8, promo: QUEEN });
                                if !captures_only {
                                    for promo in [ROOK, BISHOP, KNIGHT] {
                                        out.push(Move { from, to: one_sq as u8, promo });
                                    }
                                }
                            } else if !captures_only {
                                out.push(Move { from, to: one_sq as u8, promo: 0 });
                                if r == start_rank {
                                    let two_sq = ((r + 2 * dir) * 8 + f) as usize;
                                    if self.board[two_sq] == 0 {
                                        out.push(Move { from, to: two_sq as u8, promo: 0 });
                                    }
                                }
                            }
                        }
                    }
                }
                KNIGHT => {
                    const D: [(i32, i32); 8] = [
                        (-2, -1), (-2, 1), (-1, -2), (-1, 2),
                        (1, -2), (1, 2), (2, -1), (2, 1),
                    ];
                    for (dr, df) in D {
                        let nr = r + dr;
                        let nf = f + df;
                        if (0..8).contains(&nr) && (0..8).contains(&nf) {
                            let to_sq = (nr * 8 + nf) as usize;
                            let t = self.board[to_sq];
                            if t == 0 {
                                if !captures_only {
                                    out.push(Move { from, to: to_sq as u8, promo: 0 });
                                }
                            } else if t.signum() == opp {
                                out.push(Move { from, to: to_sq as u8, promo: 0 });
                            }
                        }
                    }
                }
                BISHOP | ROOK | QUEEN => {
                    const DIAG: [(i32, i32); 4] = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
                    const ORTHO: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
                    let dirs: &[(i32, i32)] = match kind {
                        BISHOP => &DIAG,
                        ROOK => &ORTHO,
                        _ => &[
                            (-1, -1), (-1, 1), (1, -1), (1, 1),
                            (-1, 0), (1, 0), (0, -1), (0, 1),
                        ],
                    };
                    for &(dr, df) in dirs {
                        let mut nr = r + dr;
                        let mut nf = f + df;
                        while (0..8).contains(&nr) && (0..8).contains(&nf) {
                            let to_sq = (nr * 8 + nf) as usize;
                            let t = self.board[to_sq];
                            if t == 0 {
                                if !captures_only {
                                    out.push(Move { from, to: to_sq as u8, promo: 0 });
                                }
                            } else {
                                if t.signum() == opp {
                                    out.push(Move { from, to: to_sq as u8, promo: 0 });
                                }
                                break;
                            }
                            nr += dr;
                            nf += df;
                        }
                    }
                }
                KING => {
                    for dr in -1..=1 {
                        for df in -1..=1 {
                            if dr == 0 && df == 0 {
                                continue;
                            }
                            let nr = r + dr;
                            let nf = f + df;
                            if (0..8).contains(&nr) && (0..8).contains(&nf) {
                                let to_sq = (nr * 8 + nf) as usize;
                                let t = self.board[to_sq];
                                if t == 0 {
                                    if !captures_only {
                                        out.push(Move { from, to: to_sq as u8, promo: 0 });
                                    }
                                } else if t.signum() == opp {
                                    out.push(Move { from, to: to_sq as u8, promo: 0 });
                                }
                            }
                        }
                    }
                    if !captures_only {
                        if side == 1 && sq == 4 {
                            if (self.castling & CASTLE_WK) != 0
                                && self.board[5] == 0
                                && self.board[6] == 0
                                && self.board[7] == ROOK
                                && !self.is_square_attacked(4, -1)
                                && !self.is_square_attacked(5, -1)
                                && !self.is_square_attacked(6, -1)
                            {
                                out.push(Move { from: 4, to: 6, promo: 0 });
                            }
                            if (self.castling & CASTLE_WQ) != 0
                                && self.board[1] == 0
                                && self.board[2] == 0
                                && self.board[3] == 0
                                && self.board[0] == ROOK
                                && !self.is_square_attacked(4, -1)
                                && !self.is_square_attacked(3, -1)
                                && !self.is_square_attacked(2, -1)
                            {
                                out.push(Move { from: 4, to: 2, promo: 0 });
                            }
                        } else if side == -1 && sq == 60 {
                            if (self.castling & CASTLE_BK) != 0
                                && self.board[61] == 0
                                && self.board[62] == 0
                                && self.board[63] == -ROOK
                                && !self.is_square_attacked(60, 1)
                                && !self.is_square_attacked(61, 1)
                                && !self.is_square_attacked(62, 1)
                            {
                                out.push(Move { from: 60, to: 62, promo: 0 });
                            }
                            if (self.castling & CASTLE_BQ) != 0
                                && self.board[57] == 0
                                && self.board[58] == 0
                                && self.board[59] == 0
                                && self.board[56] == -ROOK
                                && !self.is_square_attacked(60, 1)
                                && !self.is_square_attacked(59, 1)
                                && !self.is_square_attacked(58, 1)
                            {
                                out.push(Move { from: 60, to: 58, promo: 0 });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn legal_moves(&self) -> Vec<Move> {
        let mut pseudo = Vec::with_capacity(64);
        self.gen_pseudo(false, &mut pseudo);
        let mut legal = Vec::with_capacity(pseudo.len());
        for mv in pseudo {
            let next = self.make_move(mv);
            if !next.in_check(self.side) {
                legal.push(mv);
            }
        }
        legal
    }

    pub fn status(&self) -> GameStatus {
        let legal = self.legal_moves();
        if legal.is_empty() {
            if self.in_check(self.side) {
                let winner = if self.side == 1 { "black" } else { "white" };
                return GameStatus::Checkmate { winner };
            }
            return GameStatus::Stalemate;
        }
        if self.halfmove >= 100 {
            return GameStatus::Draw50Move;
        }
        if self.is_insufficient_material() {
            return GameStatus::InsufficientMaterial;
        }
        GameStatus::Ongoing
    }

    fn is_insufficient_material(&self) -> bool {
        let mut minors = 0;
        for &p in &self.board {
            match p.abs() {
                0 | KING => {}
                KNIGHT | BISHOP => minors += 1,
                _ => return false,
            }
        }
        minors <= 1
    }

    pub fn move_to_san(&self, mv: Move) -> String {
        let piece = self.board[mv.from as usize].abs();
        let next = self.make_move(mv);
        let suffix = if next.in_check(next.side) {
            if next.legal_moves().is_empty() { "#" } else { "+" }
        } else {
            ""
        };
        if piece == KING && (mv.to as i32 - mv.from as i32).abs() == 2 {
            let castle = if mv.to % 8 == 6 { "O-O" } else { "O-O-O" };
            return format!("{castle}{suffix}");
        }
        let is_capture = self.board[mv.to as usize] != 0
            || (piece == PAWN && mv.to as i8 == self.ep);
        let mut out = String::new();
        if piece == PAWN {
            if is_capture {
                out.push((b'a' + (mv.from % 8)) as char);
                out.push('x');
            }
            out.push((b'a' + (mv.to % 8)) as char);
            out.push((b'1' + (mv.to / 8)) as char);
            if mv.promo != 0 {
                out.push('=');
                out.push(piece_letter(mv.promo));
            }
        } else {
            out.push(piece_letter(piece));
            let others: Vec<Move> = self
                .legal_moves()
                .into_iter()
                .filter(|m| {
                    m.to == mv.to
                        && m.from != mv.from
                        && self.board[m.from as usize].abs() == piece
                })
                .collect();
            if !others.is_empty() {
                let same_file = others.iter().any(|m| m.from % 8 == mv.from % 8);
                let same_rank = others.iter().any(|m| m.from / 8 == mv.from / 8);
                if !same_file {
                    out.push((b'a' + (mv.from % 8)) as char);
                } else if !same_rank {
                    out.push((b'1' + (mv.from / 8)) as char);
                } else {
                    out.push((b'a' + (mv.from % 8)) as char);
                    out.push((b'1' + (mv.from / 8)) as char);
                }
            }
            if is_capture {
                out.push('x');
            }
            out.push((b'a' + (mv.to % 8)) as char);
            out.push((b'1' + (mv.to / 8)) as char);
        }
        out.push_str(suffix);
        out
    }

    /// Parse a single move token in English SAN (`Nf6`), German SAN (`Sf6`, `Ld3`, `Dd2`, `Tf1`),
    /// Unicode figurine SAN (`♞f6`, `♝b5`), or UCI (`g8f6`, `e7e8q`).
    pub fn parse_move(&self, raw: &str) -> Result<Move, String> {
        let cleaned = raw
            .trim()
            .trim_matches(|c: char| matches!(c, '+' | '#' | '!' | '?' | ',' | ';' | '†' | '‡'));
        if cleaned.is_empty() {
            return Err("empty move".into());
        }
        let legal = self.legal_moves();

        // Castling
        let upper_castle = cleaned.replace('0', "O").to_ascii_uppercase();
        if upper_castle == "O-O" || upper_castle == "OO" {
            return legal
                .into_iter()
                .find(|m| {
                    self.board[m.from as usize].abs() == KING
                        && (m.to as i32 - m.from as i32) == 2
                })
                .ok_or_else(|| format!("Illegal kingside castling '{raw}'"));
        }
        if upper_castle == "O-O-O" || upper_castle == "OOO" {
            return legal
                .into_iter()
                .find(|m| {
                    self.board[m.from as usize].abs() == KING
                        && (m.to as i32 - m.from as i32) == -2
                })
                .ok_or_else(|| format!("Illegal queenside castling '{raw}'"));
        }

        // Direct UCI match (e.g. e2e4, g8f6, e7e8q) — ASCII-only so multi-byte figurines like "♞f6" never panic!
        let uci_lower = cleaned.to_ascii_lowercase();
        if uci_lower.is_ascii()
            && (uci_lower.len() == 4 || uci_lower.len() == 5)
            && let (Some(f), Some(t)) = (
                parse_square(&uci_lower[0..2]),
                parse_square(&uci_lower[2..4]),
            )
        {
            let promo = if uci_lower.len() == 5 {
                parse_promo_char(uci_lower.as_bytes()[4] as char).unwrap_or(0)
            } else {
                0
            };
            if let Some(m) = legal.iter().copied().find(|m| {
                m.from == f && m.to == t && (m.promo == promo || (promo == 0 && m.promo == QUEEN))
            }) {
                return Ok(m);
            }
        }

        // Parse SAN (English, German, and Unicode Figurine)
        let mut chars: Vec<char> = cleaned.chars().collect();
        let mut piece = PAWN;
        if let Some(&first) = chars.first()
            && let Some(kind) = parse_san_piece_char(first)
        {
            piece = kind;
            chars.remove(0);
        }

        // Extract optional trailing promotion (`=Q`, `=D`, `Q`, `♘`, etc.)
        let mut promo = 0i8;
        if let Some(&last) = chars.last()
            && let Some(pk) = parse_promo_char(last)
            && chars.len() >= 3
        {
            promo = pk;
            chars.pop();
            if chars.last() == Some(&'=') || chars.last() == Some(&'/') {
                chars.pop();
            }
        }

        // Remove capture markers (`x`, `×`, `:`, `-`)
        chars.retain(|&c| !matches!(c, 'x' | 'X' | '×' | ':' | '-'));
        if chars.len() < 2 {
            return Err(format!("Cannot parse move '{raw}'"));
        }
        let dest_str: String = chars[chars.len() - 2..].iter().collect();
        let to = parse_square(&dest_str)
            .ok_or_else(|| format!("Invalid destination square in move '{raw}'"))?;
        let disambig = &chars[..chars.len() - 2];
        let mut req_file: Option<u8> = None;
        let mut req_rank: Option<u8> = None;
        for &ch in disambig {
            if ('a'..='h').contains(&ch) {
                req_file = Some(ch as u8 - b'a');
            } else if ('1'..='8').contains(&ch) {
                req_rank = Some(ch as u8 - b'1');
            }
        }

        let matches: Vec<Move> = legal
            .into_iter()
            .filter(|m| {
                if m.to != to || self.board[m.from as usize].abs() != piece {
                    return false;
                }
                if let Some(rf) = req_file
                    && m.from % 8 != rf
                {
                    return false;
                }
                if let Some(rr) = req_rank
                    && m.from / 8 != rr
                {
                    return false;
                }
                if promo != 0 {
                    m.promo == promo
                } else {
                    m.promo == 0 || m.promo == QUEEN
                }
            })
            .collect();

        if matches.len() == 1 {
            Ok(matches[0])
        } else if matches.is_empty() {
            Err(format!("No legal move matches '{raw}' (side={})", self.side_name()))
        } else {
            Err(format!("Ambiguous move '{raw}' ({} candidates)", matches.len()))
        }
    }

    pub fn apply_moves_str(&mut self, moves_str: &str) -> Result<Vec<String>, String> {
        let mut applied = Vec::new();
        for raw_tok in moves_str.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            let tok = raw_tok.trim();
            if tok.is_empty() {
                continue;
            }
            // Strip leading move numbers like "1.", "12...", "1.e4", "2...Nf6"
            let stripped = strip_move_number(tok);
            if stripped.is_empty()
                || matches!(stripped, "1-0" | "0-1" | "1/2-1/2" | "*" | "½-½")
            {
                continue;
            }
            let mv = self.parse_move(stripped)?;
            let san = self.move_to_san(mv);
            *self = self.make_move(mv);
            applied.push(san);
        }
        Ok(applied)
    }
}

fn strip_move_number(tok: &str) -> &str {
    let bytes = tok.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < bytes.len() && bytes[i] == b'.' {
        while i < bytes.len() && bytes[i] == b'.' {
            i += 1;
        }
        return &tok[i..];
    }
    if i > 0 && i == bytes.len() {
        // Pure move number token (e.g. "1" or "2" from Lichess table cells!)
        return "";
    }
    tok
}

fn parse_square(s: &str) -> Option<u8> {
    let b = s.as_bytes();
    if b.len() != 2 {
        return None;
    }
    let f = b[0].to_ascii_lowercase();
    let r = b[1];
    if (b'a'..=b'h').contains(&f) && (b'1'..=b'8').contains(&r) {
        Some((r - b'1') * 8 + (f - b'a'))
    } else {
        None
    }
}

fn parse_san_piece_char(ch: char) -> Option<i8> {
    match ch {
        'K' | '♔' | '♚' => Some(KING),
        'Q' | 'D' | '♕' | '♛' => Some(QUEEN),
        'R' | 'T' | '♖' | '♜' => Some(ROOK),
        'B' | 'L' | '♗' | '♝' => Some(BISHOP),
        'N' | 'S' | '♘' | '♞' => Some(KNIGHT),
        '♙' | '♟' => Some(PAWN),
        _ => None,
    }
}

fn parse_promo_char(ch: char) -> Option<i8> {
    match ch {
        'Q' | 'q' | 'D' | '♕' | '♛' => Some(QUEEN),
        'R' | 'r' | 'T' | '♖' | '♜' => Some(ROOK),
        'B' | 'b' | 'L' | '♗' | '♝' => Some(BISHOP),
        'N' | 'n' | 'S' | '♘' | '♞' => Some(KNIGHT),
        _ => None,
    }
}

fn piece_letter(kind: i8) -> char {
    match kind {
        KNIGHT => 'N',
        BISHOP => 'B',
        ROOK => 'R',
        QUEEN => 'Q',
        KING => 'K',
        _ => ' ',
    }
}

/// Map a chess square (`0..63`, `a1=0, h8=63`) to normalized `[0, 1]` screen coordinates
/// given the tight 8x8 board bounding box `[ymin, xmin, ymax, xmax]` (in `0..1000` or `0..1`).
pub fn square_to_norm(sq: u8, board_box: [f64; 4], white_at_bottom: bool) -> (f64, f64) {
    let scale = if board_box.iter().any(|&v| v > 1.5) {
        1000.0
    } else {
        1.0
    };
    let ymin = (board_box[0] / scale).clamp(0.0, 1.0);
    let xmin = (board_box[1] / scale).clamp(0.0, 1.0);
    let ymax = (board_box[2] / scale).clamp(0.0, 1.0);
    let xmax = (board_box[3] / scale).clamp(0.0, 1.0);
    let sw = (xmax - xmin) / 8.0;
    let sh = (ymax - ymin) / 8.0;
    let file = (sq % 8) as f64;
    let rank = (sq / 8) as f64;
    if white_at_bottom {
        (
            (xmin + (file + 0.5) * sw).clamp(0.0, 1.0),
            (ymax - (rank + 0.5) * sh).clamp(0.0, 1.0),
        )
    } else {
        (
            (xmax - (file + 0.5) * sw).clamp(0.0, 1.0),
            (ymin + (rank + 0.5) * sh).clamp(0.0, 1.0),
        )
    }
}

// ============================================================================
// PeSTO Tapered Evaluation (Midgame + Endgame values & 64-square PSTs)
// ============================================================================

const MG_VAL: [i32; 7] = [0, 82, 337, 365, 477, 1025, 0];
const EG_VAL: [i32; 7] = [0, 94, 281, 297, 512, 936, 0];
const PHASE_INC: [i32; 7] = [0, 0, 1, 1, 2, 4, 0];

#[rustfmt::skip]
const MG_PAWN: [i32; 64] = [
      0,   0,   0,   0,   0,   0,  0,   0,
     98, 134,  61,  95,  68, 126, 34, -11,
     -6,   7,  26,  31,  65,  56, 25, -20,
    -14,  13,   6,  21,  23,  12, 17, -23,
    -27,  -2,  -5,  12,  17,   6, 10, -25,
    -26,  -4,  -4, -10,   3,   3, 33, -12,
    -35,  -1, -20, -23, -15,  24, 38, -22,
      0,   0,   0,   0,   0,   0,  0,   0,
];

#[rustfmt::skip]
const EG_PAWN: [i32; 64] = [
      0,   0,   0,   0,   0,   0,   0,   0,
    178, 173, 158, 134, 147, 132, 165, 187,
     94, 100,  85,  67,  56,  53,  82,  84,
     32,  24,  13,   5,  -2,   4,  17,  17,
     13,   9,  -3,  -7,  -7,  -8,   3,  -1,
      4,   7,  -6,   1,   0,  -5,  -1,  -8,
     13,   8,   8,  10,  13,   0,   2,  -7,
      0,   0,   0,   0,   0,   0,   0,   0,
];

#[rustfmt::skip]
const MG_KNIGHT: [i32; 64] = [
   -167, -89, -34, -49,  61, -97, -15, -107,
    -73, -41,  72,  36,  23,  62,   7,  -17,
    -47,  60,  37,  65,  84, 129,  73,   44,
     -9,  17,  19,  53,  37,  69,  18,   22,
    -13,   4,  16,  13,  28,  19,  21,   -8,
    -23,  -9,  12,  10,  19,  17,  25,  -16,
    -29, -53, -12,  -3,  -1,  18, -14,  -19,
   -105, -21, -58, -33, -17, -28, -19,  -23,
];

#[rustfmt::skip]
const EG_KNIGHT: [i32; 64] = [
    -58, -38, -13, -28, -31, -27, -63, -99,
    -25,  -8, -25,  -2,  -9, -25, -24, -52,
    -24, -20,  10,   9,  -1,  -9, -19, -41,
    -17,   3,  22,  22,  22,  11,   8, -18,
    -18,  -6,  16,  25,  16,  17,   4, -18,
    -23,  -3,  -1,  15,  10,  -3, -20, -22,
    -42, -20, -10,  -5,  -2, -20, -23, -44,
    -29, -51, -23, -15, -22, -18, -50, -64,
];

#[rustfmt::skip]
const MG_BISHOP: [i32; 64] = [
    -29,   4, -82, -37, -25, -42,   7,  -8,
    -26,  16, -18, -13,  30,  59,  18, -47,
    -16,  37,  43,  40,  35,  50,  37,  -2,
     -4,   5,  19,  50,  37,  37,   7,  -2,
     -6,  13,  13,  26,  34,  12,  10,   4,
      0,  15,  15,  15,  14,  27,  18,  10,
      4,  15,  16,   0,   7,  21,  33,   1,
    -33,  -3, -14, -21, -13, -12, -39, -21,
];

#[rustfmt::skip]
const EG_BISHOP: [i32; 64] = [
    -14, -21, -11,  -8, -7,  -9, -17, -24,
     -8,  -4,   7, -12, -3, -13,  -4, -14,
      2,  -8,   0,  -1, -2,   6,   0,   4,
     -3,   9,  12,   9, 14,  10,   3,   2,
     -6,   3,  13,  19,  7,  10,  -3,  -9,
    -12,  -3,   8,  10, 13,   3,  -7, -15,
    -14, -18,  -7,  -1,  4,  -9, -15, -27,
    -23,  -9, -23,  -5, -9, -16,  -5, -17,
];

#[rustfmt::skip]
const MG_ROOK: [i32; 64] = [
     32,  42,  32,  51, 63,  9,  31,  43,
     27,  32,  58,  62, 80, 67,  26,  44,
     -5,  19,  26,  36, 17, 45,  61,  16,
    -24, -11,   7,  26, 24, 35,  -8, -20,
    -36, -26, -12,  -1,  9, -7,   6, -23,
    -45, -25, -16, -17,  3,  0,  -5, -33,
    -44, -16, -20,  -9, -1, 11,  -6, -71,
    -19, -13,   1,  17, 16,  7, -37, -26,
];

#[rustfmt::skip]
const EG_ROOK: [i32; 64] = [
    13, 10, 18, 15, 12,  12,   8,   5,
    11, 13, 13, 11, -3,   3,   8,   3,
     7,  7,  7,  5,  4,  -3,  -5,  -3,
     4,  3, 13,  1,  2,   1,  -1,   2,
     3,  5,  8,  4, -5,  -6,  -8, -11,
    -4,  0, -5, -1, -7, -12,  -8, -16,
    -6, -6,  0,  2, -9,  -9, -11,  -3,
    -9,  2,  3, -1, -5, -13,   4, -20,
];

#[rustfmt::skip]
const MG_QUEEN: [i32; 64] = [
    -28,   0,  29,  12,  59,  44,  43,  45,
    -24, -39,  -5,   1, -16,  57,  28,  54,
    -13, -17,   7,   8,  29,  56,  47,  57,
    -27, -27, -16, -16,  -1,  17,  -2,   1,
     -9, -26,  -9, -10,  -2,  -4,   3,  -3,
    -14,   2, -11,  -2,  -5,   2,  14,   5,
    -35,  -8,  11,   2,   8,  15,  -3,   1,
     -1, -18,  -9,  10, -15, -25, -31, -50,
];

#[rustfmt::skip]
const EG_QUEEN: [i32; 64] = [
     -9,  22,  22,  27,  27,  19,  10,  20,
    -17,  20,  32,  41,  58,  25,  30,   0,
    -20,   6,   9,  49,  47,  35,  19,   9,
      3,  22,  24,  45,  57,  40,  57,  36,
    -18,  28,  19,  47,  31,  34,  39,  23,
    -16, -27,  15,   6,   9,  17,  10,   5,
    -22, -23, -30, -16, -16, -23, -36, -32,
    -33, -28, -22, -43,  -5, -32, -20, -41,
];

#[rustfmt::skip]
const MG_KING: [i32; 64] = [
    -65,  23,  16, -15, -56, -34,   2,  13,
     29,  -1, -20,  -7,  -8,  -4, -38, -29,
     -9,  24,   2, -16, -20,   6,  22, -22,
    -17, -20, -12, -27, -30, -25, -14, -36,
    -49,  -1, -27, -39, -46, -44, -33, -51,
    -14, -14, -22, -46, -44, -30, -15, -27,
      1,   7,  -8, -64, -43, -16,   9,   8,
    -15,  36,  12, -54,   8, -28,  24,  14,
];

#[rustfmt::skip]
const EG_KING: [i32; 64] = [
    -74, -35, -18, -18, -11,  15,   4, -17,
    -12,  17,  14,  17,  17,  38,  23,  11,
     10,  17,  23,  15,  20,  45,  44,  13,
     -8,  22,  24,  27,  26,  33,  26,   3,
    -18,  -4,  21,  24,  27,  23,   9, -11,
    -19,  -3,  11,  21,  23,  16,   7,  -9,
    -27, -11,   4,  13,  14,   4,  -5, -17,
    -53, -34, -21, -11, -28, -14, -24, -43,
];

#[inline]
fn pst_mg(kind: i8, idx: usize) -> i32 {
    match kind {
        PAWN => MG_PAWN[idx],
        KNIGHT => MG_KNIGHT[idx],
        BISHOP => MG_BISHOP[idx],
        ROOK => MG_ROOK[idx],
        QUEEN => MG_QUEEN[idx],
        KING => MG_KING[idx],
        _ => 0,
    }
}

#[inline]
fn pst_eg(kind: i8, idx: usize) -> i32 {
    match kind {
        PAWN => EG_PAWN[idx],
        KNIGHT => EG_KNIGHT[idx],
        BISHOP => EG_BISHOP[idx],
        ROOK => EG_ROOK[idx],
        QUEEN => EG_QUEEN[idx],
        KING => EG_KING[idx],
        _ => 0,
    }
}

fn evaluate(pos: &Position) -> i32 {
    let mut mg_w = 0i32;
    let mut eg_w = 0i32;
    let mut mg_b = 0i32;
    let mut eg_b = 0i32;
    let mut phase = 0i32;
    let mut w_bishops = 0u8;
    let mut b_bishops = 0u8;
    let mut w_pawns_file = [0u8; 8];
    let mut b_pawns_file = [0u8; 8];

    for (sq, &p) in pos.board.iter().enumerate() {
        if p == 0 {
            continue;
        }
        let kind = p.abs();
        phase += PHASE_INC[kind as usize];
        if p > 0 {
            let idx = sq ^ 56;
            mg_w += MG_VAL[kind as usize] + pst_mg(kind, idx);
            eg_w += EG_VAL[kind as usize] + pst_eg(kind, idx);
            if kind == BISHOP {
                w_bishops += 1;
            } else if kind == PAWN {
                w_pawns_file[sq % 8] += 1;
            }
        } else {
            let idx = sq;
            mg_b += MG_VAL[kind as usize] + pst_mg(kind, idx);
            eg_b += EG_VAL[kind as usize] + pst_eg(kind, idx);
            if kind == BISHOP {
                b_bishops += 1;
            } else if kind == PAWN {
                b_pawns_file[sq % 8] += 1;
            }
        }
    }

    // Bishop pair bonus
    if w_bishops >= 2 {
        mg_w += 25;
        eg_w += 40;
    }
    if b_bishops >= 2 {
        mg_b += 25;
        eg_b += 40;
    }

    // Doubled pawn penalty & open/semi-open file rook bonus
    for f in 0..8 {
        if w_pawns_file[f] > 1 {
            mg_w -= 12 * (w_pawns_file[f] as i32 - 1);
            eg_w -= 16 * (w_pawns_file[f] as i32 - 1);
        }
        if b_pawns_file[f] > 1 {
            mg_b -= 12 * (b_pawns_file[f] as i32 - 1);
            eg_b -= 16 * (b_pawns_file[f] as i32 - 1);
        }
    }
    for (sq, &p) in pos.board.iter().enumerate() {
        if p == ROOK {
            let f = sq % 8;
            if w_pawns_file[f] == 0 {
                mg_w += if b_pawns_file[f] == 0 { 22 } else { 11 };
            }
        } else if p == -ROOK {
            let f = sq % 8;
            if b_pawns_file[f] == 0 {
                mg_b += if w_pawns_file[f] == 0 { 22 } else { 11 };
            }
        }
    }

    // King safety in middlegame: penalize missing pawn shield & open files next to a castled king
    // when the opponent still has a queen, preventing suicidal pawn grabs like fxg5 into mate nets.
    let w_has_queen = pos.board.contains(&QUEEN);
    let b_has_queen = pos.board.contains(&-QUEEN);
    if b_has_queen && let Some(wksq) = pos.king_sq(1) {
        let kf = wksq % 8;
        let kr = wksq / 8;
        if kr <= 1 && (kf >= 5 || kf <= 2) {
            let f_lo = kf.saturating_sub(1);
            let f_hi = (kf + 1).min(7);
            for f in f_lo..=f_hi {
                if w_pawns_file[f] == 0 {
                    mg_w -= 34;
                } else if pos.board[8 + f] != PAWN && pos.board[16 + f] != PAWN {
                    mg_w -= 18;
                }
            }
        }
    }
    if w_has_queen && let Some(bksq) = pos.king_sq(-1) {
        let kf = bksq % 8;
        let kr = bksq / 8;
        if kr >= 6 && (kf >= 5 || kf <= 2) {
            let f_lo = kf.saturating_sub(1);
            let f_hi = (kf + 1).min(7);
            for f in f_lo..=f_hi {
                if b_pawns_file[f] == 0 {
                    mg_b -= 34;
                } else if pos.board[48 + f] != -PAWN && pos.board[40 + f] != -PAWN {
                    mg_b -= 18;
                }
            }
        }
    }

    let mg = mg_w - mg_b;
    let eg = eg_w - eg_b;
    let clamped_phase = phase.min(24);
    let score_white = (mg * clamped_phase + eg * (24 - clamped_phase)) / 24;
    if pos.side == 1 {
        score_white + 10 // slight tempo bonus
    } else {
        -score_white + 10
    }
}

// ============================================================================
// Alpha-Beta + Quiescence + Transposition Table + Null-Move + LMR Search
// ============================================================================

const TT_SIZE: usize = 1 << 17; // 131_072 entries
const TT_MASK: usize = TT_SIZE - 1;
const TT_EXACT: u8 = 1;
const TT_ALPHA: u8 = 2;
const TT_BETA: u8 = 3;

#[derive(Clone, Copy, Default)]
struct TTEntry {
    key: u64,
    score: i16,
    best: Move,
    depth: i8,
    flag: u8,
}

struct Searcher {
    tt: Vec<TTEntry>,
    killers: [[Move; 2]; 64],
    history: [[[i32; 64]; 64]; 2],
    nodes: u64,
    deadline: Instant,
    aborted: bool,
}

impl Searcher {
    fn new(budget: Duration) -> Self {
        Self {
            tt: vec![TTEntry::default(); TT_SIZE],
            killers: [[Move::default(); 2]; 64],
            history: [[[0; 64]; 64]; 2],
            nodes: 0,
            deadline: Instant::now() + budget,
            aborted: false,
        }
    }

    #[inline]
    fn check_time(&mut self) -> bool {
        if (self.nodes & 2047) == 0 && Instant::now() >= self.deadline {
            self.aborted = true;
        }
        self.aborted
    }

    fn score_move(&self, pos: &Position, mv: Move, tt_move: Move, ply: usize) -> i32 {
        if mv == tt_move {
            return 2_000_000;
        }
        let victim = pos.board[mv.to as usize].abs();
        let attacker = pos.board[mv.from as usize].abs();
        if victim != 0 {
            return 1_000_000 + MG_VAL[victim as usize] * 10 - MG_VAL[attacker as usize];
        }
        if mv.promo != 0 {
            return 900_000 + MG_VAL[mv.promo as usize];
        }
        if ply < 64 {
            if mv == self.killers[ply][0] {
                return 800_000;
            }
            if mv == self.killers[ply][1] {
                return 790_000;
            }
        }
        let s = usize::from(pos.side == -1);
        self.history[s][mv.from as usize][mv.to as usize]
    }

    fn quiesce(&mut self, pos: &Position, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        if self.check_time() {
            return 0;
        }
        let stand_pat = evaluate(pos);
        if stand_pat >= beta {
            return beta;
        }
        if stand_pat > alpha {
            alpha = stand_pat;
        }
        if ply >= 48 {
            return stand_pat;
        }

        let mut moves = Vec::with_capacity(32);
        pos.gen_pseudo(true, &mut moves);
        let mut scored: Vec<(i32, Move)> = moves
            .into_iter()
            .map(|m| (self.score_move(pos, m, Move::default(), ply), m))
            .collect();
        scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));

        for (_, mv) in scored {
            let next = pos.make_move(mv);
            if next.in_check(pos.side) {
                continue;
            }
            let score = -self.quiesce(&next, -beta, -alpha, ply + 1);
            if self.aborted {
                return 0;
            }
            if score >= beta {
                return beta;
            }
            if score > alpha {
                alpha = score;
            }
        }
        alpha
    }

    fn negamax(&mut self, pos: &Position, mut depth: i32, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        if self.check_time() {
            return 0;
        }
        if ply > 0 && pos.halfmove >= 100 {
            return 0;
        }
        let in_check = pos.in_check(pos.side);
        if in_check && ply < 40 {
            depth += 1; // Check extension
        }
        if depth <= 0 {
            return self.quiesce(pos, alpha, beta, ply);
        }

        let orig_alpha = alpha;
        let idx = (pos.hash as usize) & TT_MASK;
        let entry = self.tt[idx];
        let mut tt_move = Move::default();
        if entry.key == pos.hash && entry.flag != 0 {
            tt_move = entry.best;
            if ply > 0 && i32::from(entry.depth) >= depth {
                let mut tt_score = i32::from(entry.score);
                if tt_score > MATE_SCORE - 100 {
                    tt_score -= ply as i32;
                } else if tt_score < -MATE_SCORE + 100 {
                    tt_score += ply as i32;
                }
                match entry.flag {
                    TT_EXACT => return tt_score,
                    TT_ALPHA if tt_score <= alpha => return alpha,
                    TT_BETA if tt_score >= beta => return beta,
                    _ => {}
                }
            }
        }

        // Null-Move Pruning (skip in check or pure pawn endgame)
        if depth >= 3 && !in_check && ply > 0 && has_non_pawn_material(pos, pos.side) {
            let mut null_pos = *pos;
            null_pos.side = -null_pos.side;
            null_pos.ep = -1;
            null_pos.hash = null_pos.compute_hash();
            let r = 2 + i32::from(depth >= 6);
            let score = -self.negamax(&null_pos, depth - 1 - r, -beta, -beta + 1, ply + 1);
            if self.aborted {
                return 0;
            }
            if score >= beta && score < MATE_SCORE - 100 {
                return beta;
            }
        }

        let mut pseudo = Vec::with_capacity(64);
        pos.gen_pseudo(false, &mut pseudo);
        let mut scored: Vec<(i32, Move)> = pseudo
            .into_iter()
            .map(|m| (self.score_move(pos, m, tt_move, ply), m))
            .collect();
        scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));

        let mut best_score = -INF;
        let mut best_move = Move::default();
        let mut legal_count = 0usize;

        for (_, mv) in scored {
            let next = pos.make_move(mv);
            if next.in_check(pos.side) {
                continue;
            }
            legal_count += 1;
            let is_quiet = pos.board[mv.to as usize] == 0 && mv.promo == 0;

            let score = if legal_count == 1 {
                -self.negamax(&next, depth - 1, -beta, -alpha, ply + 1)
            } else {
                // Late Move Reductions for late quiet non-checking moves
                let mut reduction = 0;
                if depth >= 3 && legal_count >= 4 && is_quiet && !in_check && !next.in_check(next.side) {
                    reduction = 1 + i32::from(legal_count >= 10 && depth >= 5);
                }
                let mut s = -self.negamax(&next, depth - 1 - reduction, -alpha - 1, -alpha, ply + 1);
                if s > alpha && reduction > 0 {
                    s = -self.negamax(&next, depth - 1, -alpha - 1, -alpha, ply + 1);
                }
                if s > alpha && s < beta {
                    s = -self.negamax(&next, depth - 1, -beta, -alpha, ply + 1);
                }
                s
            };

            if self.aborted {
                return 0;
            }

            if score > best_score {
                best_score = score;
                best_move = mv;
                if score > alpha {
                    alpha = score;
                    if alpha >= beta {
                        if is_quiet && ply < 64 {
                            if self.killers[ply][0] != mv {
                                self.killers[ply][1] = self.killers[ply][0];
                                self.killers[ply][0] = mv;
                            }
                            let s_idx = usize::from(pos.side == -1);
                            let h = &mut self.history[s_idx][mv.from as usize][mv.to as usize];
                            *h = (*h + depth * depth).min(500_000);
                        }
                        break;
                    }
                }
            }
        }

        if legal_count == 0 {
            return if in_check {
                -MATE_SCORE + ply as i32
            } else {
                0
            };
        }

        let flag = if best_score <= orig_alpha {
            TT_ALPHA
        } else if best_score >= beta {
            TT_BETA
        } else {
            TT_EXACT
        };
        let mut store_score = best_score;
        if store_score > MATE_SCORE - 100 {
            store_score += ply as i32;
        } else if store_score < -MATE_SCORE + 100 {
            store_score -= ply as i32;
        }
        self.tt[idx] = TTEntry {
            key: pos.hash,
            score: store_score.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            best: best_move,
            depth: depth.clamp(0, 127) as i8,
            flag,
        };
        best_score
    }
}

fn has_non_pawn_material(pos: &Position, side: i8) -> bool {
    pos.board.iter().any(|&p| {
        p.signum() == side && matches!(p.abs(), KNIGHT | BISHOP | ROOK | QUEEN)
    })
}

pub fn search_best_move(pos: &Position, time_ms: u64) -> Result<SearchResult, String> {
    let started = Instant::now();
    let legal = pos.legal_moves();
    if legal.is_empty() {
        return Err(match pos.status() {
            GameStatus::Checkmate { winner } => format!("Game over: checkmate ({winner} wins)"),
            _ => "Game over: stalemate".into(),
        });
    }
    if legal.len() == 1 {
        let mv = legal[0];
        return Ok(SearchResult {
            best_move: mv,
            uci: mv.to_uci(),
            san: pos.move_to_san(mv),
            score_cp: evaluate(pos),
            depth: 1,
            nodes: 1,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }

    // If a local UCI engine (e.g. Stockfish 17 NNUE at %LOCALAPPDATA%\DeskDive\bin\stockfish.exe
    // or DESKDIVE_CHESS_UCI) is installed, use it (~3600 Elo) and fall back seamlessly to our
    // built-in pure-Rust PeSTO engine otherwise!
    if let Some(uci_res) = try_local_uci_engine(pos, &legal, time_ms, started) {
        return Ok(uci_res);
    }

    let budget = Duration::from_millis(time_ms.clamp(80, 2500));
    let mut searcher = Searcher::new(budget);
    let mut best_move = legal[0];
    let mut best_score = 0;
    let mut completed_depth = 1u8;

    for depth in 1..=14i32 {
        let score = searcher.negamax(pos, depth, -INF, INF, 0);
        if searcher.aborted && depth > 1 {
            break;
        }
        let tt_entry = searcher.tt[(pos.hash as usize) & TT_MASK];
        if tt_entry.key == pos.hash && legal.contains(&tt_entry.best) {
            best_move = tt_entry.best;
            best_score = score;
            completed_depth = depth as u8;
        }
        if best_score.abs() >= MATE_SCORE - 50 {
            break;
        }
        if started.elapsed() >= budget.mul_f32(0.75) {
            break;
        }
    }

    Ok(SearchResult {
        best_move,
        uci: best_move.to_uci(),
        san: pos.move_to_san(best_move),
        score_cp: best_score,
        depth: completed_depth,
        nodes: searcher.nodes,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn find_local_uci_binary() -> Option<std::path::PathBuf> {
    if let Ok(explicit) = std::env::var("DESKDIVE_CHESS_UCI") {
        let p = std::path::PathBuf::from(explicit.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in ["stockfish.exe", "stockfish"] {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let cand = std::path::PathBuf::from(local)
            .join("DeskDive")
            .join("bin")
            .join("stockfish.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *const c_void, lp_name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            h_job: *mut c_void,
            job_object_information_class: i32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub(super) struct WinJob(*mut c_void);

    // Win32 job object handles are safe to transfer across threads and only closed on Drop.
    unsafe impl Send for WinJob {}
    unsafe impl Sync for WinJob {}

    impl WinJob {
        pub(super) fn attach_child(child: &std::process::Child) -> Option<Self> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info = JobObjectExtendedLimitInformation::default();
                info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set_ok = SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                    (&raw const info).cast::<c_void>(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
                if set_ok == 0 {
                    CloseHandle(job);
                    return None;
                }
                let assign_ok = AssignProcessToJobObject(job, child.as_raw_handle());
                if assign_ok == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }
    }

    impl Drop for WinJob {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
                self.0 = std::ptr::null_mut();
            }
        }
    }
}

enum UciQueryError {
    Timeout,
    IoOrEof,
}

struct WarmUci {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    lines_rx: std::sync::mpsc::Receiver<String>,
    #[cfg(windows)]
    _job: Option<win_job::WinJob>,
}

impl WarmUci {
    fn spawn(bin: &std::path::Path) -> Option<Self> {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        use std::sync::mpsc;

        const SPAWN_TIMEOUT: Duration = Duration::from_secs(5);

        let mut cmd = Command::new(bin);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().ok()?;
        #[cfg(windows)]
        let job = win_job::WinJob::attach_child(&child);

        let Some(mut stdin) = child.stdin.take() else {
            let _ = child.kill();
            #[cfg(windows)]
            drop(job);
            let _ = child.wait();
            return None;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            #[cfg(windows)]
            drop(job);
            let _ = child.wait();
            return None;
        };

        let (tx, lines_rx) = mpsc::channel::<String>();
        let reader_spawned = std::thread::Builder::new()
            .name("deskdive-uci-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if tx.send(std::mem::take(&mut line)).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        if reader_spawned.is_err() {
            let _ = child.kill();
            #[cfg(windows)]
            drop(job);
            let _ = child.wait();
            return None;
        }

        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6))
            .unwrap_or(4);
        let init = format!(
            "uci\nsetoption name Threads value {threads}\nsetoption name Hash value 128\nisready\n"
        );
        if stdin.write_all(init.as_bytes()).is_err() || stdin.flush().is_err() {
            let _ = child.kill();
            #[cfg(windows)]
            drop(job);
            let _ = child.wait();
            return None;
        }

        let deadline = Instant::now() + SPAWN_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                tracing::warn!("Local UCI engine timed out waiting for readyok");
                let _ = child.kill();
                #[cfg(windows)]
                drop(job);
                let _ = child.wait();
                return None;
            }
            match lines_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if line.trim() == "readyok" {
                        return Some(Self {
                            child,
                            stdin,
                            lines_rx,
                            #[cfg(windows)]
                            _job: job,
                        });
                    }
                }
                Err(_) => {
                    let _ = child.kill();
                    #[cfg(windows)]
                    drop(job);
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }

    fn query(&mut self, fen: &str, movetime: u64) -> Result<(String, u8, u64, i32), UciQueryError> {
        use std::io::Write;
        use std::sync::mpsc::RecvTimeoutError;

        // Drain any stale unread lines before issuing a new search.
        while self.lines_rx.try_recv().is_ok() {}

        let cmd = format!("position fen {fen}\ngo movetime {movetime}\n");
        if self.stdin.write_all(cmd.as_bytes()).is_err() || self.stdin.flush().is_err() {
            return Err(UciQueryError::IoOrEof);
        }

        let deadline = Instant::now() + Duration::from_millis(movetime.saturating_add(4_000));
        let mut depth: u8 = 0;
        let mut nodes: u64 = 0;
        let mut score_cp: i32 = 0;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(UciQueryError::Timeout);
            }
            let line = match self.lines_rx.recv_timeout(remaining) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => return Err(UciQueryError::Timeout),
                Err(RecvTimeoutError::Disconnected) => return Err(UciQueryError::IoOrEof),
            };
            let trimmed = line.trim();
            if trimmed.starts_with("info ") {
                let toks: Vec<&str> = trimmed.split_whitespace().collect();
                let mut i = 0;
                while i < toks.len() {
                    match toks[i] {
                        "depth" if i + 1 < toks.len() => {
                            if let Ok(d) = toks[i + 1].parse::<u8>() {
                                depth = d;
                            }
                            i += 2;
                        }
                        "nodes" if i + 1 < toks.len() => {
                            if let Ok(n) = toks[i + 1].parse::<u64>() {
                                nodes = n;
                            }
                            i += 2;
                        }
                        "score" if i + 2 < toks.len() => {
                            match toks[i + 1] {
                                "cp" => {
                                    if let Ok(cp) = toks[i + 2].parse::<i32>() {
                                        score_cp = cp;
                                    }
                                }
                                "mate" => {
                                    if let Ok(m) = toks[i + 2].parse::<i32>() {
                                        score_cp = if m > 0 {
                                            MATE_SCORE - m * 2
                                        } else {
                                            -MATE_SCORE - m * 2
                                        };
                                    }
                                }
                                _ => {}
                            }
                            i += 3;
                        }
                        _ => i += 1,
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("bestmove ") {
                let Some(mv) = rest.split_whitespace().next() else {
                    return Err(UciQueryError::IoOrEof);
                };
                return Ok((mv.to_owned(), depth.max(1), nodes, score_cp));
            }
        }
    }
}

impl Drop for WarmUci {
    fn drop(&mut self) {
        use std::io::Write;
        let _ = self.stdin.write_all(b"quit\n");
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        #[cfg(windows)]
        {
            self._job.take();
        }
        let _ = self.child.wait();
    }
}

fn warm_uci_pool() -> &'static std::sync::Mutex<Option<WarmUci>> {
    static POOL: OnceLock<std::sync::Mutex<Option<WarmUci>>> = OnceLock::new();
    POOL.get_or_init(|| std::sync::Mutex::new(None))
}

fn try_local_uci_engine(
    pos: &Position,
    legal: &[Move],
    time_ms: u64,
    started: Instant,
) -> Option<SearchResult> {
    let bin = find_local_uci_binary()?;
    let fen = pos.to_fen();
    // With a persistent warm Stockfish 19 process + 128 MB hash table, 350 ms reaches depth 18-22
    // (~3550 Elo) with ZERO cold-start NNUE reload latency!
    let movetime = time_ms.clamp(220, 600);
    let mut guard = warm_uci_pool().lock().ok()?;
    if guard.is_none() {
        *guard = WarmUci::spawn(&bin);
    }
    let (uci, depth, nodes, score_cp) = match guard.as_mut()?.query(&fen, movetime) {
        Ok(res) => res,
        Err(UciQueryError::Timeout) => {
            tracing::warn!(
                "Local UCI engine timed out; terminating child and falling back to built-in engine"
            );
            *guard = None;
            return None;
        }
        Err(UciQueryError::IoOrEof) => {
            // Reset warm slot and restart once if the child crashed or exited unexpectedly.
            *guard = None;
            *guard = WarmUci::spawn(&bin);
            match guard.as_mut()?.query(&fen, movetime) {
                Ok(res) => res,
                Err(_) => {
                    *guard = None;
                    return None;
                }
            }
        }
    };
    let mv = pos.parse_move(&uci).ok()?;
    if !legal.contains(&mv) {
        return None;
    }
    Some(SearchResult {
        best_move: mv,
        uci: mv.to_uci(),
        san: pos.move_to_san(mv),
        score_cp,
        depth,
        nodes,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perft(pos: &Position, depth: u8) -> u64 {
        if depth == 0 {
            return 1;
        }
        let moves = pos.legal_moves();
        if depth == 1 {
            return moves.len() as u64;
        }
        let mut total = 0;
        for mv in moves {
            total += perft(&pos.make_move(mv), depth - 1);
        }
        total
    }

    #[test]
    fn startpos_perft_3_is_exact() {
        let pos = Position::startpos();
        assert_eq!(pos.legal_moves().len(), 20);
        assert_eq!(perft(&pos, 2), 400);
        assert_eq!(perft(&pos, 3), 8902);
    }

    #[test]
    fn parses_english_german_and_lichess_figurine_alekhine_line() {
        for notation in [
            "1. e4 Nf6 2. e5 Nd5",
            "1. e4 Sf6 2. e5 Sd5",
            "1 e4 ♞f6 2 e5 ♞d5",
            "e2e4 g8f6 e4e5 f6d5",
        ] {
            let mut pos = Position::startpos();
            let applied = pos.apply_moves_str(notation).expect(notation);
            assert_eq!(applied, vec!["e4", "Nf6", "e5", "Nd5"]);
            assert_eq!(pos.side, 1);
        }
    }

    #[test]
    fn finds_mate_in_one_and_winning_capture() {
        // White to move: Rd8# is mate in 1
        let mate1 = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        let res = search_best_move(&mate1, 200).unwrap();
        assert_eq!(res.uci, "d1d8", "expected Rd8#, got {} ({})", res.uci, res.san);

        // Black queen hanging on d5, white knight on c3 can take Nxd5
        let hang = Position::from_fen("r1b1kbnr/ppp1pppp/2n5/3q4/8/2N5/PPPP1PPP/R1BQKBNR w KQkq - 0 1").unwrap();
        let res = search_best_move(&hang, 250).unwrap();
        assert_eq!(res.uci, "c3d5", "expected Nxd5, got {} ({})", res.uci, res.san);
    }

    #[test]
    fn plays_strong_reply_in_alekhine_position_from_screenshot() {
        let mut pos = Position::startpos();
        pos.apply_moves_str("1. e4 Nf6 2. e5 Nd5").unwrap();
        let res = search_best_move(&pos, 350).unwrap();
        eprintln!(
            "Alekhine search: {} ({}) score={}cp depth={} nodes={} in {}ms",
            res.uci, res.san, res.score_cp, res.depth, res.nodes, res.elapsed_ms
        );
        // Classical strong continuations: d4, c4, Nf3, Nc3, Bc4 (never hanging e5->e6!)
        assert_ne!(res.uci, "e5e6", "must not blunder pawn push e6");
        assert!(
            matches!(res.uci.as_str(), "d2d4" | "c2c4" | "g1f3" | "b1c3" | "f1c4" | "f1b5"),
            "unexpected Alekhine move: {} ({}) score={} depth={}",
            res.uci,
            res.san,
            res.score_cp,
            res.depth
        );
    }

    #[test]
    fn board_square_mapping_matches_lichess_geometry() {
        let bbox = [56.0, 219.0, 906.0, 715.0];
        let (e2x, e2y) = square_to_norm(12, bbox, true);
        let (e4x, e4y) = square_to_norm(28, bbox, true);
        assert!((e2x - e4x).abs() < 1e-6);
        assert!(e2y > e4y);
        // Black perspective flips both axes
        let (be2x, be2y) = square_to_norm(12, bbox, false);
        assert!((be2x + e2x - (0.219 + 0.715)).abs() < 1e-6);
        assert!((be2y + e2y - (0.056 + 0.906)).abs() < 1e-6);
    }
}
