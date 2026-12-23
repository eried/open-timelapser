// How far sound must be ahead of pictures for a Mac's video writer. Temporary, for mac-try.yml.
#include "media.m"

static int try_it(int seconds, double lead, bool hevc, int w, int h, bool sound, bool first) {
  char why[256] = "";
  int fps = 30, rate = 48000, per = rate / fps, total = seconds * fps;
  int ahead = lead < 0 ? total : (int)(lead * fps);
  void *p = otl_mac_writer("/tmp/probe.mp4", w, h, fps, hevc, 12000000, sound ? rate : 0, why);
  if (!p) return printf("  no writer: %s\n", why), 1;
  OtlWriter *me = (__bridge OtlWriter *)p;
  uint8_t *v = malloc(w * h * 3 / 2);
  int16_t *s = malloc(per * 4);
  int64_t given = 0;
  bool ok = true;
  int n = 0;
  CFAbsoluteTime t = CFAbsoluteTimeGetCurrent();
  double longest = 0;
  for (; ok && n < total; n++) {
    for (int turn = 0; ok && turn < 2; turn++) {
      if ((turn == 0) == first) {
        for (; sound && ok && given <= n + ahead && given < total; given++) {
          for (int i = 0; i < per; i++) s[2 * i] = s[2 * i + 1] = (int16_t)(8000 * sin((given * per + i) * 0.0576));
          ok = otl_mac_sound(p, s, per, rate, why);
          if (ok && given == total - 1) ok = otl_mac_sound_ends(p, why);
        }
      } else {
        for (int i = 0; i < w * h * 3 / 2; i++) v[i] = 40 + ((i * 7 + n * 13 + (i >> 9) * 31) & 127);
        CFAbsoluteTime a = CFAbsoluteTimeGetCurrent();
        ok = otl_mac_picture(p, v, n, why);
        longest = fmax(longest, CFAbsoluteTimeGetCurrent() - a);
      }
    }
  }
  if (ok) ok = otl_mac_finish(p, why);
  printf("%s %2d s, lead %5.1f, %s %dx%d, %s first: at picture %d of %d, sound given %lld, waiting %lu, wants picture %d sound %d, status %ld, longest wait %.2f, took %.1f %s\n",
         ok ? "OK  " : "FAIL", seconds, lead, hevc ? "hevc" : "h264", w, h, first ? "sound" : "picture", n, total, given, (unsigned long)me->sounds.count,
         me->video.readyForMoreMediaData, me->audio.readyForMoreMediaData, (long)me->w.status, longest, CFAbsoluteTimeGetCurrent() - t, why);
  fflush(stdout);
  otl_mac_writer_free(p);
  free(v), free(s);
  return !ok;
}

int main(void) {
  try_it(5, 0, false, 1080, 1080, false, false);
  double leads[] = {0, 0.5, 1, 2, 3, 5, 10, -1};
  for (int k = 0; k < 8; k++) try_it(20, leads[k], false, 1080, 1080, true, false);
  try_it(5, 2, false, 1080, 1080, true, false);
  try_it(5, 2, false, 1080, 1080, true, true);
  try_it(5, -1, false, 1080, 1080, true, true);
  try_it(20, 2, true, 3840, 1920, true, false);
  try_it(20, -1, true, 3840, 1920, true, false);
}
