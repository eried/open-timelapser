#ifndef RUNNER_DROP_TARGET_H_
#define RUNNER_DROP_TARGET_H_

#include <flutter/binary_messenger.h>
#include <windows.h>

// Takes folders and files dropped on the window, and tells the app on the
// channel opentimelapser/drop: "over" while some are held above the window,
// "drop" with their paths.
class DropTarget {
 public:
  DropTarget(HWND window, flutter::BinaryMessenger* messenger);
  ~DropTarget();

  DropTarget(const DropTarget&) = delete;
  DropTarget& operator=(const DropTarget&) = delete;

 private:
  HWND window_;
};

#endif  // RUNNER_DROP_TARGET_H_
