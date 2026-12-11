//! Component lifecycle tests for `SM83Init`, `SM83Deinit` and the hotplug entry points.

use std::cell::RefCell;
use std::rc::Rc;

use sm83::{CpuComponent, CpuState, InterruptHandler, Memory, Sm83};

struct NullMemory;

impl Memory for NullMemory {
    fn cpu_load8(&mut self, _cpu: &mut CpuState, _address: u16) -> u8 {
        0
    }

    fn load8(&mut self, _cpu: &mut CpuState, _address: u16) -> u8 {
        0
    }

    fn store8(&mut self, _cpu: &mut CpuState, _address: u16, _value: u8) {}

    fn set_active_region(&mut self, _cpu: &mut CpuState, _address: u16) {}
}

struct NullIrq;

impl InterruptHandler for NullIrq {}

struct Component {
    name: &'static str,
    log: Rc<RefCell<Vec<String>>>,
}

impl CpuComponent for Component {
    fn id(&self) -> u32 {
        0
    }

    fn init(&mut self, _cpu: &mut CpuState) {
        self.log.borrow_mut().push(format!("init {}", self.name));
    }

    fn deinit(&mut self) {
        self.log.borrow_mut().push(format!("deinit {}", self.name));
    }
}

fn component(name: &'static str, log: &Rc<RefCell<Vec<String>>>) -> Box<dyn CpuComponent> {
    Box::new(Component {
        name,
        log: log.clone(),
    })
}

#[test]
fn init_deinit_and_hotplug_order_matches_c() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut cpu = Sm83::new(NullMemory, NullIrq);
    cpu.set_components(
        component("master", &log),
        vec![component("first", &log), component("second", &log)],
    );

    cpu.init();
    assert_eq!(
        *log.borrow(),
        vec![
            "init master".to_owned(),
            "init first".to_owned(),
            "init second".to_owned()
        ]
    );

    log.borrow_mut().clear();
    cpu.hotplug_attach(1);
    assert_eq!(*log.borrow(), vec!["init second".to_owned()]);

    log.borrow_mut().clear();
    cpu.hotplug_attach(2);
    assert!(log.borrow().is_empty(), "out-of-range attach is ignored");

    log.borrow_mut().clear();
    cpu.hotplug_detach(0);
    assert_eq!(*log.borrow(), vec!["deinit first".to_owned()]);

    log.borrow_mut().clear();
    cpu.hotplug_detach(9);
    assert!(log.borrow().is_empty(), "out-of-range detach is ignored");

    log.borrow_mut().clear();
    cpu.deinit();
    assert_eq!(
        *log.borrow(),
        vec![
            "deinit master".to_owned(),
            "deinit first".to_owned(),
            "deinit second".to_owned()
        ]
    );
}
