//! Controller hotplug, sensors and rumble exercised through SDL's virtual joystick.
//!
//! The integration test process runs with `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy`, the
//! same headless setup the cinema tests use. A virtual game controller is attached with
//! `SDL_JoystickAttachVirtual`, so the device-added/removed events and the raw tilt axes are the
//! real SDL paths without hardware.

use std::ffi::CStr;
use std::sync::Mutex;

use mgba_sdl::players::Players;
use sdl2::event::Event;

/// The tests share SDL's joystick list; run them one at a time.
static SDL_LOCK: Mutex<()> = Mutex::new(());

fn attach_virtual_controller(sdl: &sdl2::Sdl) -> i32 {
    let index = unsafe {
        sdl2::sys::SDL_JoystickAttachVirtual(
            sdl2::sys::SDL_JoystickType::SDL_JOYSTICK_TYPE_GAMECONTROLLER,
            4,
            16,
            1,
        )
    };
    assert!(
        index >= 0,
        "virtual joystick attach failed: {}",
        sdl2::get_error()
    );
    eprintln!(
        "attached index {index}, count {}, err {}",
        unsafe { sdl2::sys::SDL_NumJoysticks() },
        sdl2::get_error()
    );
    // Register a mapping so SDL reports it as a game controller.
    unsafe {
        let guid = sdl2::sys::SDL_JoystickGetDeviceGUID(index);
        let mut buffer = [0i8; 64];
        sdl2::sys::SDL_JoystickGetGUIDString(guid, buffer.as_mut_ptr(), 64);
        let guid = CStr::from_ptr(buffer.as_ptr())
            .to_string_lossy()
            .to_string();
        let mapping = format!(
            "{guid},Virtual Controller,a:b0,b:b1,x:b2,y:b3,back:b4,start:b5,leftshoulder:b6,rightshoulder:b7,dpup:h0.1,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,leftx:a0,lefty:a1,"
        );
        let c_mapping = std::ffi::CString::new(mapping).unwrap();
        sdl2::sys::SDL_GameControllerAddMapping(c_mapping.as_ptr());
    }
    // Let SDL emit the controller/joystick device-added events for the new device.
    let _ = sdl.game_controller().map(|subsystem| subsystem.update());
    unsafe {
        sdl2::sys::SDL_PumpEvents();
        sdl2::sys::SDL_JoystickUpdate();
    }
    index
}

#[test]
fn virtual_controller_hotplug_reaches_the_player_set() {
    let _guard = SDL_LOCK.lock().expect("test lock");
    let sdl = sdl2::init().expect("SDL");
    let index = attach_virtual_controller(&sdl);
    let mut event_pump = sdl.event_pump().expect("event pump");
    let mut players = Players::empty(&sdl);
    let mut added = 0;
    for _ in 0..8 {
        for event in event_pump.poll_iter() {
            if let Event::ControllerDeviceAdded { which, .. } = event
                && players.device_added(which)
            {
                added += 1;
            }
        }
    }
    if added == 0 {
        // Some SDL builds only create the controller when the device is (re)attached after the
        // mapping exists.
        unsafe {
            sdl2::sys::SDL_JoystickDetachVirtual(index);
        }
        let _ = attach_virtual_controller(&sdl);
        for _ in 0..8 {
            for event in event_pump.poll_iter() {
                if let Event::ControllerDeviceAdded { which, .. } = event
                    && players.device_added(which)
                {
                    added += 1;
                }
            }
        }
    }
    assert_eq!(added, 1, "no controller device-added event");
    assert_eq!(players.len(), 1);
    // The opened raw handle answers `SDL_JoystickGetAxis`; the default tilt axis is 2 and reads
    // the virtual device's neutral 0.
    assert_eq!(players.axis(2), Some(0));
    let instance = players.instance_ids()[0];
    assert!(players.device_removed(instance));
    assert!(players.is_empty());

    // Detach the virtual device so the next test starts clean.
    unsafe {
        let _ = sdl2::sys::SDL_JoystickDetachVirtual(index);
    }
}
