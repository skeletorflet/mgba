//! `mTiming`, ported from `src/core/timing.c`.
//!
//! Events are stored in an arena and referenced by id; their callbacks receive `&mut Timing`,
//! so a callback may schedule or deschedule events like the C code does. The ordered lists,
//! priority ties, interrupt/reroot behavior and 32-bit wrapping match the C scheduler.

pub type EventId = usize;

type Callback = Box<dyn FnMut(&mut Timing, usize, i32)>;

struct EventSlot {
    when: u32,
    priority: u32,
    context: usize,
    callback: Callback,
}

pub struct Timing {
    root: Vec<EventId>,
    reroot: Option<Vec<EventId>>,
    global_cycles: u64,
    master_cycles: u32,
    relative_cycles: i32,
    next_event: i32,
    events: Vec<EventSlot>,
}

impl Timing {
    pub fn new(relative_cycles: i32, next_event: i32) -> Self {
        Self {
            root: Vec::new(),
            reroot: None,
            global_cycles: 0,
            master_cycles: 0,
            relative_cycles,
            next_event,
            events: Vec::new(),
        }
    }

    pub fn add_event(
        &mut self,
        priority: u32,
        context: usize,
        callback: impl FnMut(&mut Timing, usize, i32) + 'static,
    ) -> EventId {
        self.events.push(EventSlot {
            when: 0,
            priority,
            context,
            callback: Box::new(callback),
        });
        self.events.len() - 1
    }

    pub fn clear(&mut self) {
        self.root.clear();
        self.reroot = None;
        self.global_cycles = 0;
        self.master_cycles = 0;
    }

    pub fn interrupt(&mut self) {
        if self.root.is_empty() {
            return;
        }
        self.reroot = Some(std::mem::take(&mut self.root));
    }

    pub fn schedule(&mut self, event: EventId, when: i32) {
        let next_event = when.wrapping_add(self.relative_cycles);
        let slot = &mut self.events[event];
        slot.when = (next_event as u32).wrapping_add(self.master_cycles);
        if next_event < self.next_event {
            self.next_event = next_event;
        }
        let priority = slot.priority;

        let master = self.master_cycles;
        let chain = self.reroot.as_ref().unwrap_or(&self.root);
        let mut index = 0;
        while index < chain.len() {
            let other = &self.events[chain[index]];
            let other_when = other.when.wrapping_sub(master) as i32;
            if other_when > next_event || (other_when == next_event && other.priority > priority) {
                break;
            }
            index += 1;
        }
        let list = if let Some(reroot) = &mut self.reroot {
            reroot
        } else {
            &mut self.root
        };
        list.insert(index, event);
    }

    pub fn schedule_absolute(&mut self, event: EventId, when: i32) {
        self.schedule(event, when.wrapping_sub(self.current_time()));
    }

    pub fn deschedule(&mut self, event: EventId) {
        if let Some(reroot) = &mut self.reroot {
            if let Some(index) = reroot.iter().position(|&scheduled| scheduled == event) {
                reroot.remove(index);
                if reroot.is_empty() {
                    self.reroot = None;
                }
            }
            return;
        }
        if let Some(index) = self.root.iter().position(|&scheduled| scheduled == event) {
            self.root.remove(index);
        }
    }

    pub fn is_scheduled(&self, event: EventId) -> bool {
        let list = if self.root.is_empty() {
            self.reroot.as_deref().unwrap_or(&[])
        } else {
            &self.root
        };
        list.contains(&event)
    }

    pub fn tick(&mut self, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles as u32);
        let master = self.master_cycles;
        while !self.root.is_empty() {
            let event = self.root.remove(0);
            let next_when = self.events[event].when.wrapping_sub(master) as i32;
            if next_when > 0 {
                self.root.insert(0, event);
                return next_when;
            }
            let context = self.events[event].context;
            let mut callback =
                std::mem::replace(&mut self.events[event].callback, Box::new(|_, _, _| {}));
            callback(self, context, -next_when);
            self.events[event].callback = callback;
        }
        if let Some(reroot) = self.reroot.take() {
            self.root = reroot;
            self.next_event = self.next_event_time();
        }
        self.next_event
    }

    pub fn current_time(&self) -> i32 {
        self.master_cycles.wrapping_add(self.relative_cycles as u32) as i32
    }

    pub fn global_time(&self) -> u64 {
        self.global_cycles
            .wrapping_add(self.relative_cycles as i64 as u64)
    }

    pub fn next_event_time(&self) -> i32 {
        match self.root.first() {
            None => i32::MAX,
            Some(&event) => {
                let when = self.events[event].when.wrapping_sub(self.master_cycles) as i32;
                when.wrapping_sub(self.relative_cycles)
            }
        }
    }

    pub fn until(&self, event: EventId) -> i32 {
        let when = self.events[event].when.wrapping_sub(self.master_cycles) as i32;
        when.wrapping_sub(self.relative_cycles)
    }

    /// The C frontends update these shared values between ticks; the port exposes them.
    pub fn relative_cycles(&self) -> i32 {
        self.relative_cycles
    }

    pub fn set_relative_cycles(&mut self, cycles: i32) {
        self.relative_cycles = cycles;
    }

    pub fn next_event(&self) -> i32 {
        self.next_event
    }

    pub fn set_next_event(&mut self, next: i32) {
        self.next_event = next;
    }

    pub fn master_cycles(&self) -> u32 {
        self.master_cycles
    }
}

impl Timing {
    /// Debug introspection used by the differential tests.
    pub fn chain_lengths(&self) -> (usize, usize) {
        (self.root.len(), self.reroot.as_ref().map_or(0, Vec::len))
    }
}

impl Timing {
    /// Debug introspection used by the differential tests.
    pub fn chain_ids(&self) -> (Vec<usize>, Vec<usize>) {
        (self.root.clone(), self.reroot.clone().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::Timing;

    #[test]
    fn callbacks_can_schedule_more_events() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut timing = Timing::new(0, 0);

        let log_a = Rc::clone(&log);
        let a = timing.add_event(0, 0, move |timing, _, late| {
            log_a.borrow_mut().push(("a", late));
            timing.schedule(1, 3);
        });
        let log_b = Rc::clone(&log);
        let _ = timing.add_event(0, 1, move |_, _, late| {
            log_b.borrow_mut().push(("b", late));
        });

        timing.schedule(a, 5);
        assert_eq!(timing.tick(5), 3);
        assert_eq!(timing.tick(3), 0);
        assert_eq!(*log.borrow(), vec![("a", 0), ("b", 0)]);
    }
}
