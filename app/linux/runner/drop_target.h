#ifndef RUNNER_DROP_TARGET_H_
#define RUNNER_DROP_TARGET_H_

#include <flutter_linux/flutter_linux.h>

// Takes folders and files dropped on the window, and tells the app on the
// channel opentimelapser/drop: "over" while some are held above the window,
// "drop" with their paths.
void drop_start(FlView* view);

#endif  // RUNNER_DROP_TARGET_H_
