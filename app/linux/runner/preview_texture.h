#ifndef RUNNER_PREVIEW_TEXTURE_H_
#define RUNNER_PREVIEW_TEXTURE_H_

#include <flutter_linux/flutter_linux.h>

// The live picture: the engine hands over pixels, Flutter shows them.
// Answers "texture" on the channel opentimelapser/preview.
void preview_start(FlView* view);

// Returns only when no picture is being handed over.
void preview_stop();

#endif  // RUNNER_PREVIEW_TEXTURE_H_
