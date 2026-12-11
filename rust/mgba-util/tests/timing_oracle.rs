//! Differential tests for the `mTiming` scheduler against `src/core/timing.c`.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use mgba_util::timing::Timing;

unsafe extern "C" {
    fn oracle_timing_new() -> *mut c_void;
    fn oracle_timing_free(context: *mut c_void);
    fn oracle_timing_set_priority(context: *mut c_void, id: i32, priority: u32);
    fn oracle_timing_set_relative(context: *mut c_void, relative: i32);
    fn oracle_timing_schedule(context: *mut c_void, id: i32, when: i32);
    fn oracle_timing_schedule_absolute(context: *mut c_void, id: i32, when: i32);
    fn oracle_timing_deschedule(context: *mut c_void, id: i32);
    fn oracle_timing_is_scheduled(context: *mut c_void, id: i32) -> i32;
    fn oracle_timing_interrupt(context: *mut c_void);
    fn oracle_timing_clear(context: *mut c_void);
    fn oracle_timing_tick(context: *mut c_void, cycles: i32) -> i32;
    fn oracle_timing_current(context: *mut c_void) -> i32;
    fn oracle_timing_global(context: *mut c_void) -> u64;
    fn oracle_timing_next(context: *mut c_void) -> i32;
    fn oracle_timing_until(context: *mut c_void, id: i32) -> i32;
    fn oracle_timing_next_event_value(context: *mut c_void) -> i32;
    fn oracle_timing_master(context: *mut c_void) -> u32;
    fn oracle_timing_log_count(context: *mut c_void) -> i32;
    fn oracle_timing_log_id(context: *mut c_void, index: i32) -> i32;
    fn oracle_timing_log_late(context: *mut c_void, index: i32) -> i32;
    fn oracle_timing_clear_log(context: *mut c_void);
    fn oracle_timing_root_count(context: *mut c_void) -> usize;
    fn oracle_timing_dump_root(context: *mut c_void, ids: *mut i32, capacity: usize) -> usize;
    fn oracle_timing_dump_reroot(context: *mut c_void, ids: *mut i32, capacity: usize) -> usize;
    fn oracle_timing_reroot_count(context: *mut c_void) -> usize;
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }
}

const EVENTS: usize = 8;

#[test]
fn timing_matches_c() {
    let mut rng = Rng(0x0FED_CBA9_8765_4321);
    let c = unsafe { oracle_timing_new() };
    let log = Rc::new(RefCell::new(Vec::<(usize, i32)>::new()));
    let mut rust = Timing::new(0, 0);

    for id in 0..EVENTS {
        let priority = rng.range(4) as u32;
        unsafe { oracle_timing_set_priority(c, id as i32, priority) };
        let log = Rc::clone(&log);
        rust.add_event(priority, id, move |_, _, late| {
            log.borrow_mut().push((id, late));
        });
    }

    for step in 0..5000 {
        let id = rng.range(EVENTS);
        let op = rng.range(8);
        match op {
            0 | 1 => {
                if !rust.is_scheduled(id) {
                    let when = rng.range(200) as i32 - 50;
                    unsafe { oracle_timing_schedule(c, id as i32, when) };
                    rust.schedule(id, when);
                }
            }
            2 => {
                if !rust.is_scheduled(id) {
                    let when = rng.range(200) as i32 - 50;
                    unsafe { oracle_timing_schedule_absolute(c, id as i32, when) };
                    rust.schedule_absolute(id, when);
                }
            }
            3 => {
                unsafe { oracle_timing_deschedule(c, id as i32) };
                rust.deschedule(id);
            }
            4 => {
                unsafe { oracle_timing_interrupt(c) };
                rust.interrupt();
            }
            5 | 6 => {
                let cycles = rng.range(100) as i32 - 10;
                eprintln!("tick {cycles}");
                let c_result = unsafe { oracle_timing_tick(c, cycles) };
                let rust_result = rust.tick(cycles);
                assert_eq!(rust_result, c_result, "tick at step {step}");
                assert_logs(&log, c);
                log.borrow_mut().clear();
                unsafe { oracle_timing_clear_log(c) };
            }
            7 => {
                let relative = rng.range(200) as i32 - 100;
                unsafe { oracle_timing_set_relative(c, relative) };
                rust.set_relative_cycles(relative);
            }
            _ => {
                unsafe { oracle_timing_clear(c) };
                rust.clear();
            }
        }

        let rust_counts = rust.chain_lengths();
        let c_counts = (unsafe { oracle_timing_root_count(c) }, unsafe {
            oracle_timing_reroot_count(c)
        });
        if rust_counts != c_counts {
            eprintln!("DIVERGE step {step} rust {rust_counts:?} c {c_counts:?}");
            panic!("chains diverge");
        }
        let (rust_root, rust_reroot) = rust.chain_ids();
        let mut c_root = [0i32; 64];
        let mut c_reroot = [0i32; 64];
        let c_root_len = unsafe { oracle_timing_dump_root(c, c_root.as_mut_ptr(), c_root.len()) };
        let c_reroot_len =
            unsafe { oracle_timing_dump_reroot(c, c_reroot.as_mut_ptr(), c_reroot.len()) };
        let c_root_ids: Vec<usize> = c_root[..c_root_len].iter().map(|&id| id as usize).collect();
        let c_reroot_ids: Vec<usize> = c_reroot[..c_reroot_len]
            .iter()
            .map(|&id| id as usize)
            .collect();
        if rust_root != c_root_ids || rust_reroot != c_reroot_ids {
            eprintln!(
                "DIVERGE ids step {step}: rust {rust_root:?}/{rust_reroot:?} c {c_root_ids:?}/{c_reroot_ids:?}"
            );
            panic!("chain contents diverge");
        }
        if (30..=40).contains(&step) {
            eprintln!(
                "STATE {step} rust {rust_root:?}/{rust_reroot:?} c {c_root_ids:?}/{c_reroot_ids:?}"
            );
        }
        assert_eq!(rust.current_time(), unsafe { oracle_timing_current(c) });
        assert_eq!(rust.global_time(), unsafe { oracle_timing_global(c) });
        assert_eq!(rust.next_event_time(), unsafe { oracle_timing_next(c) });
        assert_eq!(rust.next_event(), unsafe {
            oracle_timing_next_event_value(c)
        });
        assert_eq!(rust.master_cycles(), unsafe { oracle_timing_master(c) });
        for event in 0..EVENTS {
            let c_scheduled = unsafe { oracle_timing_is_scheduled(c, event as i32) } != 0;
            assert_eq!(rust.is_scheduled(event), c_scheduled, "scheduled {event}");
            if c_scheduled {
                assert_eq!(
                    rust.until(event),
                    unsafe { oracle_timing_until(c, event as i32) },
                    "until {event}"
                );
            }
        }
    }
    unsafe { oracle_timing_free(c) };
}

fn assert_logs(log: &Rc<RefCell<Vec<(usize, i32)>>>, c: *mut c_void) {
    let rust_log = log.borrow();
    let count = unsafe { oracle_timing_log_count(c) } as usize;
    assert_eq!(rust_log.len(), count);
    for (index, (id, late)) in rust_log.iter().enumerate() {
        assert_eq!(
            (*id as i32, *late),
            (unsafe { oracle_timing_log_id(c, index as i32) }, unsafe {
                oracle_timing_log_late(c, index as i32)
            })
        );
    }
}
