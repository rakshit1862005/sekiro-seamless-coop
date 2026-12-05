//! Local Wolf test. The normal multiplayer session owns damage on the other PC.
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::game::{self, Chr};
use crate::peers::{MAX_PLAYERS, PeerId};
use crate::{hook, log, native};

// Keep the gameplay HP separate from the host vitality in animation replay frames.
static LOST: [AtomicI32; MAX_PLAYERS] = [const { AtomicI32::new(0) }; MAX_PLAYERS];
static STAGED: AtomicBool = AtomicBool::new(false);
static HOST_DOWN: AtomicBool = AtomicBool::new(false);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

fn remaining(max: i32, lost: i32) -> i32 { max.saturating_sub(lost).max(0) }

pub fn hp(peer: PeerId, max: i32) -> i32 {
    remaining(max, LOST[peer.index()].load(Ordering::Acquire))
}

pub fn refill() {
    for lost in &LOST { lost.store(0, Ordering::Release); }
}

pub fn set_host_down(down: bool) -> bool {
    HOST_DOWN.swap(down, Ordering::AcqRel) != down
}

pub fn replay_paused() -> bool { staged() || HOST_DOWN.load(Ordering::Acquire) }

/// Some story transfers keep the same player object and never yield a loading frame.
/// Wait for a living host in a stable destination before healing or respawning echoes.
#[derive(Default)]
pub struct Regroup {
    block: Option<i32>,
    destination: Option<(i32, Instant)>,
    tutorial_done: Option<bool>,
    pending_duel: bool,
    saw_duel_scene: bool,
}

impl Regroup {
    pub fn update(&mut self, now: Instant, block: Option<i32>, tutorial: Option<bool>, story: bool, ready: bool) -> Option<&'static str> {
        if let Some(done) = tutorial {
            if self.tutorial_done == Some(false) && done { self.pending_duel = true; }
            self.tutorial_done = Some(done);
        }
        self.saw_duel_scene |= self.pending_duel && story;
        let Some(block) = block.filter(|b| *b >= 0) else { self.destination = None; return None };
        if story || !ready {
            self.destination = None;
            return None;
        }
        let old = *self.block.get_or_insert(block);
        if old == block && !self.saw_duel_scene { self.destination = None; return None; }
        let (candidate, since) = self.destination.get_or_insert((block, now));
        if *candidate != block { *candidate = block; *since = now; }
        if now.saturating_duration_since(*since) < Duration::from_secs(1) { return None; }
        let reason = if self.saw_duel_scene { "tutorial duel ended" } else { "area changed" };
        self.block = Some(block);
        self.destination = None;
        self.pending_duel = false;
        self.saw_duel_scene = false;
        Some(reason)
    }
}

pub fn staged() -> bool { STAGED.load(Ordering::Acquire) }

pub fn set_staged(on: bool) -> bool {
    STAGED.swap(on, Ordering::AcqRel) != on
}

/// Side and depth are in the lead Wolf's local X/Z plane. Leave the central shot open.
pub fn scene_position(peer: PeerId, anchor: [f32; 3], angle: f32) -> Option<[f32; 3]> {
    const MARKS: [[f32; 2]; 5] = [[-1.25, -0.85], [1.25, -0.85], [0., -1.8], [-2.25, -1.8], [2.25, -1.8]];
    let [side, depth] = *MARKS.get(peer.index().checked_sub(1)?)?;
    if !game::sane_pos(anchor) || !game::sane_angle(angle) { return None; }
    let (sin, cos) = angle.sin_cos();
    let pos = [anchor[0] + side * cos + depth * sin, anchor[1], anchor[2] - side * sin + depth * cos];
    game::sane_pos(pos).then_some(pos)
}

enum Contact { Out(PeerId), In(PeerId) }

// The game has already resolved the weapon contact and team rules at this point.
fn contact(attacker: Option<PeerId>, victim: Option<PeerId>, other_class: i32) -> Option<Contact> {
    if !(3..=6).contains(&other_class) { return None; } // NPC combatant
    match (attacker, victim) {
        (Some(wolf), None) => Some(Contact::Out(wolf)),
        (None, Some(wolf)) => Some(Contact::In(wolf)),
        _ => None,
    }
}

type Route = extern "C" fn(usize, usize, usize);
type ApplyLocal = extern "C" fn(usize, usize, usize, u8);
const DAMAGE_ROUTE: usize = 0xB6A040;
const APPLY_LOCAL: usize = 0xB68FF0;
const CHARACTER_CLASS: usize = 0xB6F4C0;

pub fn install() {
    // Local test launcher only. These are the complete, position-independent pushes
    // at the start of Sekiro 1.06's character hit dispatcher.
    const ENTRY: &[u8] = &[0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57];
    if let Some(original) = hook::install_detour(DAMAGE_ROUTE, ENTRY, route_hit as *const () as usize, "solo Wolf combat") {
        ORIGINAL.store(original, Ordering::Release);
    }
}

extern "C" fn route_hit(module: usize, source: usize, hit: usize) {
    let address = ORIGINAL.load(Ordering::Acquire);
    if address == 0 { return; }
    let original: Route = unsafe { std::mem::transmute(address) };
    let Some(target) = game::read_ptr(module.wrapping_add(8)) else { return original(module, source, hit) };
    let source_peer = native::peer_of_chr(source);
    let target_peer = native::peer_of_chr(target);
    if source == 0 || hit == 0 || (source_peer.is_none() && target_peer.is_none()) {
        return original(module, source, hit);
    }
    let class: extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(game::module_base() + CHARACTER_CLASS) };
    let other = if target_peer.is_some() { source } else { target };
    let Some(contact) = contact(source_peer, target_peer, class(other)) else { return original(module, source, hit) };
    if replay_paused() || crate::cutscene::active() || game::load_pending() { return; }
    // Keep special scripted hits under the game's own rules.
    if game::read::<u8>(hit + 0x1C9) != Some(0) { return original(module, source, hit); }
    let Some(max) = game::player().and_then(Chr::max_hp).filter(|m| *m > 0) else { return original(module, source, hit) };
    let victim = Chr(target);
    let apply: ApplyLocal = unsafe { std::mem::transmute(game::module_base() + APPLY_LOCAL) };
    match contact {
        Contact::Out(peer) => {
            if hp(peer, max) == 0 { return; }
            let before = victim.hp();
            apply(module, source, hit, 0);
            if let (Some(old), Some(new)) = (before, victim.hp()) {
                log::line(&format!("wolf combat: Wolf {} hit entity {:?}, HP {old} -> {new}", peer.slot(), victim.entity_id()));
            }
        }
        Contact::In(peer) => {
            let before = hp(peer, max);
            if before == 0 { return; }
            if !victim.set_hp(before) { return original(module, source, hit); }
            apply(module, source, hit, 0);
            if let Some(after) = victim.hp() {
                let loss = before - after.clamp(0, before);
                let _ = LOST[peer.index()].try_update(Ordering::AcqRel, Ordering::Acquire,
                    |lost| Some(lost.saturating_add(loss).min(max)));
                log::line(&format!("wolf combat: entity {:?} hit Wolf {}, HP {before} -> {}",
                    Chr(source).entity_id(), peer.slot(), hp(peer, max)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn genichiro_to_temple_regroups_once_after_the_host_has_control() {
        let start = Instant::now();
        for temple in [3, 4] {
            let mut party = Regroup::default();
            let mut sample = |ms, block, flag, story, alive| {
                party.update(start + Duration::from_millis(ms), block, Some(flag), story, alive)
            };
            assert_eq!(sample(0, Some(3), false, false, true), None);
            assert_eq!(sample(100, Some(3), true, true, false), None);
            assert_eq!(sample(500, None, true, false, false), None);
            assert_eq!(sample(600, Some(temple), true, true, true), None);
            assert_eq!(sample(800, Some(temple), true, false, true), None);
            assert_eq!(sample(1801, Some(temple), true, false, true), Some("tutorial duel ended"));
            assert_eq!(sample(6000, Some(temple), true, false, true), None);
        }
    }

    #[test]
    fn ordinary_host_death_in_place_and_transient_blocks_do_not_heal_the_party() {
        let start = Instant::now();
        let mut party = Regroup::default();
        let mut sample = |ms, block, ready| party.update(start + Duration::from_millis(ms), Some(block), Some(true), false, ready);
        assert_eq!(sample(0, 4, true), None);
        assert_eq!(sample(100, 4, false), None);
        assert_eq!(sample(4000, 4, true), None);
        assert_eq!(sample(5000, -1, true), None);
        assert_eq!(sample(5100, 5, true), None);
        assert_eq!(sample(5200, 4, true), None);
        assert_eq!(sample(6000, 5, true), None);
        assert_eq!(sample(7100, 5, true), Some("area changed"));
    }
    #[test]
    fn only_one_echo_and_an_npc_can_resolve_a_pack_hit() {
        let wolf = PeerId(1);
        assert!(matches!(contact(Some(wolf), None, 5), Some(Contact::Out(_))));
        assert!(matches!(contact(None, Some(wolf), 5), Some(Contact::In(_))));
        for class in [0, 1, 2] { assert!(contact(Some(wolf), None, class).is_none()); }
        assert!(contact(Some(wolf), Some(PeerId(2)), 5).is_none());
        assert!(contact(None, None, 5).is_none());
        assert_eq!((remaining(288, 90), remaining(288, 0), remaining(288, 300)), (198, 288, 0));
    }
    #[test]
    fn shot_marks_are_distinct_rotate_with_the_lead_and_keep_floor_height() {
        let anchor = [40., 7., -50.];
        let marks: Vec<_> = (1..=5).map(|i| scene_position(PeerId(i), anchor, 0.).unwrap()).collect();
        for (i, p) in marks.iter().enumerate() {
            assert_eq!(p[1], anchor[1]);
            assert!(!marks[..i].contains(p));
            let r = scene_position(PeerId(i as u8 + 1), anchor, std::f32::consts::FRAC_PI_2).unwrap();
            assert!((r[0] - anchor[0] - (p[2] - anchor[2])).abs() < 0.001);
        }
        assert!(scene_position(PeerId::HOST, anchor, 0.).is_none());
        assert!(scene_position(PeerId(1), anchor, f32::NAN).is_none());
    }
}
