#ifndef RUNNER_WINDOW_PLACE_H_
#define RUNNER_WINDOW_PLACE_H_

#include <windows.h>

#include <algorithm>

// Where the window is, in pixels. When it is |whole| it fills its screen, and
// |at| is where it goes back to.
struct WindowPlace {
  RECT at;
  BOOL whole;
};

// The place for the first start: in the middle of the |room| the taskbar leaves
// on the screen. A window that does not fit fills the screen.
constexpr WindowPlace FirstPlace(LONG w, LONG h, RECT room) {
  const LONG rw = room.right - room.left, rh = room.bottom - room.top;
  const bool whole = w > rw || h > rh;
  if (whole) {
    w = std::min(w, rw * 9 / 10);
    h = std::min(h, rh * 9 / 10);
  }
  const LONG x = room.left + (rw - w) / 2, y = room.top + (rh - h) / 2;
  return {{x, y, x + w, y + h}, whole};
}

// Whether a window can go back to where it was left. Screens go away, and get
// smaller.
constexpr bool StillThere(RECT at, RECT room) {
  const LONG middle = (at.left + at.right) / 2;
  // Its borders, which can't be seen, may stick out.
  const LONG w = (room.right - room.left) * 21 / 20;
  const LONG h = (room.bottom - room.top) * 21 / 20;
  return at.right - at.left <= w && at.bottom - at.top <= h &&
         middle >= room.left && middle < room.right &&
         at.top > room.top - 20 && at.top < room.bottom - 20;
}

// Tried whenever this is built, on a laptop with 1920 x 1080 and a taskbar.
constexpr RECT kLaptop = {0, 0, 1920, 1032};
constexpr bool Inside(RECT a, RECT b) {
  return a.left >= b.left && a.top >= b.top && a.right <= b.right &&
         a.bottom <= b.bottom && a.left < a.right && a.top < a.bottom;
}
static_assert(!FirstPlace(1480, 940, kLaptop).whole, "it fits");
static_assert(FirstPlace(1480, 940, kLaptop).at.left == 220 &&
                  FirstPlace(1480, 940, kLaptop).at.bottom == 986,
              "in the middle, as large as asked for");
static_assert(FirstPlace(1850, 1175, kLaptop).whole &&
                  Inside(FirstPlace(1850, 1175, kLaptop).at, kLaptop),
              "too high at 125%");
static_assert(Inside(FirstPlace(1480, 940, {-1280, 40, 0, 1024}).at,
                     {-1280, 40, 0, 1024}),
              "on a smaller screen to the left");
static_assert(StillThere({300, 200, 1500, 900}, kLaptop), "nothing changed");
static_assert(StillThere({-8, 0, 1928, 1040}, kLaptop), "as wide as the screen");
static_assert(StillThere({1000, 600, 2480, 1540}, kLaptop), "half outside");
static_assert(!StillThere({1900, 200, 3100, 900}, kLaptop),
              "its title is on a screen that is gone");
static_assert(!StillThere({300, -700, 1500, 200}, kLaptop),
              "its title is above the screen");
static_assert(!StillThere({0, 0, 2560, 1400}, kLaptop), "the screen shrank");

#endif  // RUNNER_WINDOW_PLACE_H_
