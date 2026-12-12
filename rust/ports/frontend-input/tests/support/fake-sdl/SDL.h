/* Minimal SDL 2 surface used by src/platform/sdl/sdl-events.c, for the differential oracle.
 *
 * Every function is an inline no-op: the oracle only calls mSDLInitBindingsGBA and the mapping
 * helpers below it, so none of the device code ever runs. Constants match SDL 2's public values.
 */
#ifndef FRONTEND_INPUT_FAKE_SDL_H
#define FRONTEND_INPUT_FAKE_SDL_H

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define SDL_VERSION_ATLEAST(X, Y, Z) ((X) == 2)
#define SDL_TRUE 1
#define SDL_FALSE 0

typedef int32_t SDL_JoystickID;
typedef int32_t SDL_Keycode;
typedef uint16_t SDL_Keymod;
typedef int SDL_bool;

struct SDL_Joystick;
struct SDL_GameController;
struct SDL_Haptic;
struct SDL_Window;
typedef struct SDL_Joystick SDL_Joystick;
typedef struct SDL_GameController SDL_GameController;
typedef struct SDL_Haptic SDL_Haptic;
typedef struct SDL_Window SDL_Window;

typedef struct SDL_JoystickGUID {
	uint8_t data[16];
} SDL_JoystickGUID;

/* SDL_GameControllerButton */
enum {
	SDL_CONTROLLER_BUTTON_INVALID = -1,
	SDL_CONTROLLER_BUTTON_A = 0,
	SDL_CONTROLLER_BUTTON_B,
	SDL_CONTROLLER_BUTTON_X,
	SDL_CONTROLLER_BUTTON_Y,
	SDL_CONTROLLER_BUTTON_BACK,
	SDL_CONTROLLER_BUTTON_GUIDE,
	SDL_CONTROLLER_BUTTON_START,
	SDL_CONTROLLER_BUTTON_LEFTSTICK,
	SDL_CONTROLLER_BUTTON_RIGHTSTICK,
	SDL_CONTROLLER_BUTTON_LEFTSHOULDER,
	SDL_CONTROLLER_BUTTON_RIGHTSHOULDER,
	SDL_CONTROLLER_BUTTON_DPAD_UP,
	SDL_CONTROLLER_BUTTON_DPAD_DOWN,
	SDL_CONTROLLER_BUTTON_DPAD_LEFT,
	SDL_CONTROLLER_BUTTON_DPAD_RIGHT,
	SDL_CONTROLLER_BUTTON_MISC1,
	SDL_CONTROLLER_BUTTON_PADDLE1,
	SDL_CONTROLLER_BUTTON_PADDLE2,
	SDL_CONTROLLER_BUTTON_PADDLE3,
	SDL_CONTROLLER_BUTTON_PADDLE4,
	SDL_CONTROLLER_BUTTON_TOUCHPAD,
	SDL_CONTROLLER_BUTTON_MAX
};

/* SDL_GameControllerAxis */
enum {
	SDL_CONTROLLER_AXIS_INVALID = -1,
	SDL_CONTROLLER_AXIS_LEFTX = 0,
	SDL_CONTROLLER_AXIS_LEFTY,
	SDL_CONTROLLER_AXIS_RIGHTX,
	SDL_CONTROLLER_AXIS_RIGHTY,
	SDL_CONTROLLER_AXIS_TRIGGERLEFT,
	SDL_CONTROLLER_AXIS_TRIGGERRIGHT,
	SDL_CONTROLLER_AXIS_MAX
};

typedef int SDL_GameControllerButton;
typedef int SDL_GameControllerAxis;

/* SDL_GameControllerType */
enum {
	SDL_CONTROLLER_TYPE_UNKNOWN = 0,
	SDL_CONTROLLER_TYPE_XBOX360 = 1,
	SDL_CONTROLLER_TYPE_XBOXONE = 2,
	SDL_CONTROLLER_TYPE_PS3 = 3,
	SDL_CONTROLLER_TYPE_PS4 = 4,
	SDL_CONTROLLER_TYPE_PS5 = 5,
	SDL_CONTROLLER_TYPE_NINTENDO_SWITCH_PRO = 6
};

/* SDL_Keycode */
enum {
	SDLK_RETURN = 0x0D,
	SDLK_ESCAPE = 0x1B,
	SDLK_BACKSPACE = 0x08,
	SDLK_TAB = 0x09,
	SDLK_SPACE = 0x20,
	SDLK_BACKQUOTE = 0x60,
	SDLK_BACKSLASH = 0x5C,
	SDLK_UP = 0x40000052,
	SDLK_DOWN = 0x40000051,
	SDLK_LEFT = 0x40000050,
	SDLK_RIGHT = 0x4000004F,
	SDLK_INSERT = 0x40000049,
	SDLK_HOME = 0x4000004A,
	SDLK_PAGEUP = 0x4000004B,
	SDLK_DELETE = 0x4000004C,
	SDLK_END = 0x4000004D,
	SDLK_PAGEDOWN = 0x4000004E,
	SDLK_F1 = 0x4000003A,
	SDLK_F2 = 0x4000003B,
	SDLK_F3 = 0x4000003C,
	SDLK_F4 = 0x4000003D,
	SDLK_F5 = 0x4000003E,
	SDLK_F6 = 0x4000003F,
	SDLK_F7 = 0x40000040,
	SDLK_F8 = 0x40000041,
	SDLK_F9 = 0x40000042,
	SDLK_F10 = 0x40000043,
	SDLK_F11 = 0x40000044,
	SDLK_F12 = 0x40000045,
	SDLK_LCTRL = 0x400000E0,
	SDLK_LSHIFT = 0x400000E1,
	SDLK_LALT = 0x400000E2,
	SDLK_RCTRL = 0x400000E4,
	SDLK_RSHIFT = 0x400000E5,
	SDLK_RALT = 0x400000E6,
	SDLK_a = 'a',
	SDLK_f = 'f',
	SDLK_n = 'n',
	SDLK_p = 'p',
	SDLK_r = 'r',
	SDLK_s = 's',
	SDLK_x = 'x',
	SDLK_z = 'z'
};

/* SDL_Keymod */
enum {
	KMOD_NONE = 0x0000,
	KMOD_LSHIFT = 0x0001,
	KMOD_RSHIFT = 0x0002,
	KMOD_LCTRL = 0x0040,
	KMOD_RCTRL = 0x0080,
	KMOD_LALT = 0x0100,
	KMOD_RALT = 0x0200,
	KMOD_LGUI = 0x0400,
	KMOD_RGUI = 0x0800,
	KMOD_NUM = 0x1000,
	KMOD_CAPS = 0x2000,
	KMOD_CTRL = KMOD_LCTRL | KMOD_RCTRL,
	KMOD_SHIFT = KMOD_LSHIFT | KMOD_RSHIFT,
	KMOD_ALT = KMOD_LALT | KMOD_RALT,
	KMOD_GUI = KMOD_LGUI | KMOD_RGUI
};

/* SDL_EventType */
enum {
	SDL_QUIT = 0x100,
	SDL_WINDOWEVENT = 0x200,
	SDL_KEYDOWN = 0x300,
	SDL_KEYUP = 0x301,
	SDL_JOYAXISMOTION = 0x600,
	SDL_JOYHATMOTION = 0x602,
	SDL_JOYBUTTONDOWN = 0x603,
	SDL_JOYBUTTONUP = 0x604,
	SDL_JOYDEVICEADDED = 0x605,
	SDL_JOYDEVICEREMOVED = 0x606,
	SDL_CONTROLLERAXISMOTION = 0x650,
	SDL_CONTROLLERBUTTONDOWN = 0x653,
	SDL_CONTROLLERBUTTONUP = 0x654,
	SDL_VIDEORESIZE = 0x700
};

enum {
	SDL_WINDOWEVENT_SIZE_CHANGED = 5,
	SDL_GETEVENT = 2,
	SDL_ENABLE = 1,
	SDL_INIT_VIDEO = 0x00000020,
	SDL_INIT_JOYSTICK = 0x00000200,
	SDL_INIT_HAPTIC = 0x00001000,
	SDL_INIT_GAMECONTROLLER = 0x00002000,
	SDL_WINDOW_FULLSCREEN_DESKTOP = 0x00001001,
	SDL_SENSOR_ACCEL = 1,
	SDL_SENSOR_GYRO = 2,
	SDL_HINT_OVERRIDE = 1,
	SDL_DEFAULT_REPEAT_DELAY = 500,
	SDL_DEFAULT_REPEAT_INTERVAL = 30
};

#define SDL_HINT_NO_SIGNAL_HANDLERS "SDL_NO_SIGNAL_HANDLERS"
#define SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS "SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS"
#define SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP "SDL_WINDOWS_ENABLE_MESSAGELOOP"
#define SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN "SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN"
#define SDL_GAMEPAD_BUTTON_SOUTH SDL_CONTROLLER_BUTTON_A
#define SDL_GAMEPAD_BUTTON_EAST SDL_CONTROLLER_BUTTON_B
#define SDL_GAMEPAD_BUTTON_WEST SDL_CONTROLLER_BUTTON_X
#define SDL_GAMEPAD_BUTTON_NORTH SDL_CONTROLLER_BUTTON_Y

typedef struct SDL_Keysym {
	SDL_Keycode sym;
	SDL_Keymod mod;
	uint32_t scancode;
	uint32_t unused;
} SDL_Keysym;

typedef struct SDL_KeyboardEvent {
	uint32_t type;
	uint32_t timestamp;
	uint32_t windowID;
	uint8_t state;
	uint8_t repeat;
	uint8_t padding2;
	uint8_t padding3;
	SDL_Keysym keysym;
} SDL_KeyboardEvent;

typedef struct SDL_ControllerButtonEvent {
	uint32_t type;
	uint32_t timestamp;
	int32_t which;
	uint8_t button;
	uint8_t state;
	uint8_t padding1;
	uint8_t padding2;
} SDL_ControllerButtonEvent;

typedef struct SDL_ControllerAxisEvent {
	uint32_t type;
	uint32_t timestamp;
	int32_t which;
	uint8_t axis;
	uint8_t padding1;
	uint8_t padding2;
	uint8_t padding3;
	int16_t value;
} SDL_ControllerAxisEvent;

typedef struct SDL_JoyButtonEvent {
	uint32_t type;
	uint32_t timestamp;
	SDL_JoystickID which;
	uint8_t button;
	uint8_t state;
	uint8_t padding1;
	uint8_t padding2;
} SDL_JoyButtonEvent;

typedef struct SDL_JoyHatEvent {
	uint32_t type;
	uint32_t timestamp;
	SDL_JoystickID which;
	uint8_t hat;
	uint8_t value;
	uint8_t padding1;
	uint8_t padding2;
} SDL_JoyHatEvent;

typedef struct SDL_JoyAxisEvent {
	uint32_t type;
	uint32_t timestamp;
	SDL_JoystickID which;
	uint8_t axis;
	uint8_t padding1;
	uint8_t padding2;
	uint8_t padding3;
	int16_t value;
} SDL_JoyAxisEvent;

typedef struct SDL_JoyDeviceEvent {
	uint32_t type;
	uint32_t timestamp;
	SDL_JoystickID which;
} SDL_JoyDeviceEvent;

typedef struct SDL_WindowEvent {
	uint32_t type;
	uint32_t timestamp;
	uint32_t windowID;
	uint8_t event;
	uint8_t padding1;
	uint8_t padding2;
	uint8_t padding3;
	int32_t data1;
	int32_t data2;
} SDL_WindowEvent;

typedef union SDL_Event {
	uint32_t type;
	SDL_KeyboardEvent key;
	SDL_ControllerButtonEvent cbutton;
	SDL_ControllerAxisEvent caxis;
	SDL_JoyButtonEvent jbutton;
	SDL_JoyHatEvent jhat;
	SDL_JoyAxisEvent jaxis;
	SDL_JoyDeviceEvent jdevice;
	SDL_WindowEvent window;
	uint8_t padding[56];
} SDL_Event;

/* Device API: inline no-ops. */
static inline int SDL_InitSubSystem(uint32_t flags) {
	(void) flags;
	return 0;
}
static inline void SDL_QuitSubSystem(uint32_t flags) {
	(void) flags;
}
static inline const char* SDL_GetError(void) {
	return "";
}
static inline SDL_bool SDL_SetHint(const char* name, const char* value) {
	(void) name;
	(void) value;
	return SDL_TRUE;
}
static inline SDL_bool SDL_SetHintWithPriority(const char* name, const char* value, int priority) {
	(void) name;
	(void) value;
	(void) priority;
	return SDL_TRUE;
}
static inline SDL_bool SDL_ResetHint(const char* name) {
	(void) name;
	return SDL_TRUE;
}
static inline int SDL_GameControllerAddMappingsFromFile(const char* path) {
	(void) path;
	return 0;
}
static inline int SDL_NumJoysticks(void) {
	return 0;
}
static inline SDL_Joystick* SDL_JoystickOpen(int index) {
	(void) index;
	return NULL;
}
static inline void SDL_JoystickClose(SDL_Joystick* joystick) {
	(void) joystick;
}
static inline SDL_JoystickID SDL_JoystickInstanceID(SDL_Joystick* joystick) {
	(void) joystick;
	return 0;
}
static inline int SDL_JoystickIndex(SDL_Joystick* joystick) {
	(void) joystick;
	return 0;
}
static inline const char* SDL_JoystickName(SDL_Joystick* joystick) {
	(void) joystick;
	return "";
}
static inline const char* SDL_JoystickGetSerial(SDL_Joystick* joystick) {
	(void) joystick;
	return NULL;
}
static inline int SDL_JoystickNumAxes(SDL_Joystick* joystick) {
	(void) joystick;
	return 0;
}
static inline int16_t SDL_JoystickGetAxis(SDL_Joystick* joystick, int axis) {
	(void) joystick;
	(void) axis;
	return 0;
}
static inline SDL_JoystickGUID SDL_JoystickGetGUID(SDL_Joystick* joystick) {
	SDL_JoystickGUID guid;
	memset(&guid, 0, sizeof(guid));
	(void) joystick;
	return guid;
}
static inline void SDL_GUIDToString(SDL_JoystickGUID guid, char* out, int size) {
	(void) guid;
	if (out && size > 0) {
		out[0] = '\0';
	}
}
static inline void SDL_JoystickGetGUIDString(SDL_JoystickGUID guid, char* out, int size) {
	SDL_GUIDToString(guid, out, size);
}
static inline void SDL_JoystickUpdate(void) {}
static inline int SDL_JoystickEventState(int state) {
	(void) state;
	return 0;
}
static inline int SDL_JoystickRumble(SDL_Joystick* joystick, uint16_t low, uint16_t high, uint32_t duration) {
	(void) joystick;
	(void) low;
	(void) high;
	(void) duration;
	return 0;
}
static inline SDL_GameController* SDL_GameControllerOpen(int index) {
	(void) index;
	return NULL;
}
static inline void SDL_GameControllerClose(SDL_GameController* controller) {
	(void) controller;
}
static inline int SDL_GameControllerGetType(SDL_GameController* controller) {
	(void) controller;
	return SDL_CONTROLLER_TYPE_UNKNOWN;
}
static inline SDL_bool SDL_GameControllerHasRumble(SDL_GameController* controller) {
	(void) controller;
	return SDL_FALSE;
}
static inline int SDL_GameControllerRumble(SDL_GameController* controller, uint16_t low, uint16_t high, uint32_t duration) {
	(void) controller;
	(void) low;
	(void) high;
	(void) duration;
	return 0;
}
static inline SDL_bool SDL_GameControllerHasSensor(SDL_GameController* controller, int type) {
	(void) controller;
	(void) type;
	return SDL_FALSE;
}
static inline SDL_bool SDL_GameControllerIsSensorEnabled(SDL_GameController* controller, int type) {
	(void) controller;
	(void) type;
	return SDL_FALSE;
}
static inline int SDL_GameControllerSetSensorEnabled(SDL_GameController* controller, int type, SDL_bool enabled) {
	(void) controller;
	(void) type;
	(void) enabled;
	return 0;
}
static inline int SDL_GameControllerGetSensorData(SDL_GameController* controller, int type, float* data, int count) {
	(void) controller;
	(void) type;
	(void) data;
	(void) count;
	return -1;
}
static inline SDL_Haptic* SDL_HapticOpenFromJoystick(SDL_Joystick* joystick) {
	(void) joystick;
	return NULL;
}
static inline void SDL_HapticClose(SDL_Haptic* haptic) {
	(void) haptic;
}
static inline int SDL_HapticRumbleInit(SDL_Haptic* haptic) {
	(void) haptic;
	return 0;
}
static inline int SDL_HapticRumbleSupported(SDL_Haptic* haptic) {
	(void) haptic;
	return 0;
}
static inline int SDL_HapticRumblePlay(SDL_Haptic* haptic, float strength, uint32_t length) {
	(void) haptic;
	(void) strength;
	(void) length;
	return 0;
}
static inline int SDL_HapticRumbleStop(SDL_Haptic* haptic) {
	(void) haptic;
	return 0;
}
static inline void SDL_PumpEvents(void) {}
static inline int SDL_PeepEvents(SDL_Event* events, int numevents, int action, uint32_t min, uint32_t max) {
	(void) events;
	(void) numevents;
	(void) action;
	(void) min;
	(void) max;
	return 0;
}
static inline void SDL_free(void* memory) {
	free(memory);
}
static inline int SDL_SetWindowFullscreen(SDL_Window* window, uint32_t flags) {
	(void) window;
	(void) flags;
	return 0;
}
static inline void SDL_DisableScreenSaver(void) {}
static inline void SDL_EnableScreenSaver(void) {}
static inline int SDL_EnableKeyRepeat(int delay, int interval) {
	(void) delay;
	(void) interval;
	return 0;
}

#endif
