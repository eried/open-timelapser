// Video files, Opus sound and the speakers on a Mac, through the parts macOS comes with.
// Called from mac.rs. Functions that can fail put the reason in `why`, which holds 256 bytes.

#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#include <pthread.h>

static void say(char *why, NSError *e, NSString *otherwise) {
  NSString *s = e ? e.localizedDescription : otherwise;
  strlcpy(why, s.UTF8String ?: "unknown", 256);
}

// --- Writing ---------------------------------------------------------------------------------

@interface OtlWriter : NSObject {
 @public
  AVAssetWriter *w;
  AVAssetWriterInput *video, *audio;
  AVAssetWriterInputPixelBufferAdaptor *frames;
  CMAudioFormatDescriptionRef heard;
  NSURL *path, *notes;
  // Sound that waits until the writer wants it.
  NSMutableArray *sounds;
  bool all_sound, sound_ended;
  int width, height, fps;
  int64_t sent, last;
}
@end
@implementation OtlWriter
- (void)dealloc {
  if (heard) CFRelease(heard);
  if (notes) [NSFileManager.defaultManager removeItemAtURL:notes error:nil];
}
@end

static AudioStreamBasicDescription pcm16(int rate) {
  AudioStreamBasicDescription d = {0};
  d.mSampleRate = rate;
  d.mFormatID = kAudioFormatLinearPCM;
  d.mFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked;
  d.mBytesPerPacket = d.mBytesPerFrame = 4;
  d.mFramesPerPacket = 1;
  d.mChannelsPerFrame = 2;
  d.mBitsPerChannel = 16;
  return d;
}

static void *make_writer(const char *path, int w, int h, int fps, bool hevc, int bitrate, int rate, char *why) {
  @autoreleasepool {
    NSURL *url = [NSURL fileURLWithPath:@(path)];
    [NSFileManager.defaultManager removeItemAtURL:url error:nil];
    NSError *e = nil;
    OtlWriter *me = [OtlWriter new];
    me->width = w, me->height = h, me->fps = fps, me->last = -1;
    me->w = [AVAssetWriter assetWriterWithURL:url fileType:AVFileTypeMPEG4 error:&e];
    if (!me->w) return say(why, e, @"no writer"), NULL;
    me->w.shouldOptimizeForNetworkUse = YES;
    // Its temporary files would otherwise lie beside the video, and stay there after a failure.
    me->path = url;
    me->notes = [NSFileManager.defaultManager URLForDirectory:NSItemReplacementDirectory inDomain:NSUserDomainMask appropriateForURL:url create:YES error:nil];
    if (me->notes) me->w.directoryForTemporaryFiles = me->notes;
    // A picture that stands on its own every two seconds makes the video easy to cut.
    NSMutableDictionary *coding = [@{AVVideoAverageBitRateKey : @(bitrate), AVVideoExpectedSourceFrameRateKey : @(fps), AVVideoMaxKeyFrameIntervalDurationKey : @2} mutableCopy];
    if (!hevc) coding[AVVideoProfileLevelKey] = AVVideoProfileLevelH264HighAutoLevel;
    NSDictionary *set = @{
      AVVideoCodecKey : hevc ? AVVideoCodecTypeHEVC : AVVideoCodecTypeH264,
      AVVideoWidthKey : @(w),
      AVVideoHeightKey : @(h),
      AVVideoCompressionPropertiesKey : coding,
      AVVideoColorPropertiesKey : @{
        AVVideoColorPrimariesKey : AVVideoColorPrimaries_ITU_R_709_2,
        AVVideoTransferFunctionKey : AVVideoTransferFunction_ITU_R_709_2,
        AVVideoYCbCrMatrixKey : AVVideoYCbCrMatrix_ITU_R_709_2,
      },
    };
    if (![me->w canApplyOutputSettings:set forMediaType:AVMediaTypeVideo]) return say(why, nil, @"the size is not supported"), NULL;
    me->video = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:set];
    me->video.expectsMediaDataInRealTime = NO;
    me->frames = [AVAssetWriterInputPixelBufferAdaptor
        assetWriterInputPixelBufferAdaptorWithAssetWriterInput:me->video
                                   sourcePixelBufferAttributes:@{
                                     (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
                                     (id)kCVPixelBufferWidthKey : @(w),
                                     (id)kCVPixelBufferHeightKey : @(h),
                                     (id)kCVPixelBufferIOSurfacePropertiesKey : @{},
                                   }];
    [me->w addInput:me->video];
    if (rate) {
      me->sounds = [NSMutableArray new];
      AudioStreamBasicDescription d = pcm16(rate);
      CMAudioFormatDescriptionCreate(NULL, &d, 0, NULL, 0, NULL, NULL, &me->heard);
      me->audio = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeAudio
                                                     outputSettings:@{AVFormatIDKey : @(kAudioFormatMPEG4AAC), AVSampleRateKey : @(rate), AVNumberOfChannelsKey : @2, AVEncoderBitRateKey : @192000}];
      me->audio.expectsMediaDataInRealTime = NO;
      [me->w addInput:me->audio];
    }
    if (![me->w startWriting]) return say(why, me->w.error, @"could not start"), NULL;
    [me->w startSessionAtSourceTime:kCMTimeZero];
    return (void *)CFBridgingRetain(me);
  }
}

void *otl_mac_writer(const char *path, int w, int h, int fps, bool hevc, int bitrate, int rate, char *why) {
  // A size that no Mac can code may be answered with an exception, which would end the app.
  @try {
    return make_writer(path, w, h, fps, hevc, bitrate, rate, why);
  } @catch (NSException *x) {
    return say(why, nil, x.reason), NULL;
  }
}

// Hands over as much of the waiting sound as the writer wants now. The writer must hear at once
// that it has all of it: until then it waits for more, and takes no pictures.
static bool hand_over(OtlWriter *me) {
  while (me->sounds.count && me->audio.readyForMoreMediaData) {
    if (![me->audio appendSampleBuffer:(__bridge CMSampleBufferRef)me->sounds[0]]) return false;
    [me->sounds removeObjectAtIndex:0];
  }
  if (me->all_sound && !me->sounds.count && !me->sound_ended) {
    [me->audio markAsFinished];
    me->sound_ended = true;
  }
  return true;
}

// Waits until the writer wants a picture, or with `sound` until it has all sound. It takes them in
// turns, so sound goes in while a picture waits.
static bool ready(OtlWriter *me, bool sound, char *why) {
  for (CFAbsoluteTime until = CFAbsoluteTimeGetCurrent() + 60; CFAbsoluteTimeGetCurrent() < until; usleep(1000)) {
    if (me->w.status != AVAssetWriterStatusWriting || !hand_over(me)) break;
    if (sound ? me->sounds.count == 0 : me->video.readyForMoreMediaData) return true;
  }
  say(why, me->w.error, @"the encoder stopped");
  return false;
}

bool otl_mac_picture(void *p, const uint8_t *nv12, int64_t n, char *why) {
  @autoreleasepool {
    OtlWriter *me = (__bridge OtlWriter *)p;
    if (!ready(me, false, why)) return false;
    CVPixelBufferRef b = NULL;
    if (CVPixelBufferPoolCreatePixelBuffer(NULL, me->frames.pixelBufferPool, &b) != kCVReturnSuccess) return say(why, nil, @"no room for a picture"), false;
    CVPixelBufferLockBaseAddress(b, 0);
    for (int part = 0; part < 2; part++) {
      uint8_t *to = CVPixelBufferGetBaseAddressOfPlane(b, part);
      size_t row = CVPixelBufferGetBytesPerRowOfPlane(b, part);
      const uint8_t *from = nv12 + (part ? (size_t)me->width * me->height : 0);
      for (int y = 0; y < (part ? me->height / 2 : me->height); y++) memcpy(to + y * row, from + (size_t)y * me->width, me->width);
    }
    CVPixelBufferUnlockBaseAddress(b, 0);
    bool ok = [me->frames appendPixelBuffer:b withPresentationTime:CMTimeMake(n, me->fps)];
    CVPixelBufferRelease(b);
    if (!ok) say(why, me->w.error, @"a picture was refused");
    me->last = n;
    return ok;
  }
}

bool otl_mac_sound(void *p, const int16_t *pcm, int64_t count, int rate, char *why) {
  @autoreleasepool {
    OtlWriter *me = (__bridge OtlWriter *)p;
    CMBlockBufferRef b = NULL;
    size_t bytes = count * 4;
    CMSampleBufferRef s = NULL;
    OSStatus r = CMBlockBufferCreateWithMemoryBlock(NULL, NULL, bytes, NULL, NULL, 0, bytes, kCMBlockBufferAssureMemoryNowFlag, &b);
    if (!r) r = CMBlockBufferReplaceDataBytes(pcm, b, 0, bytes);
    if (!r) r = CMAudioSampleBufferCreateReadyWithPacketDescriptions(NULL, b, me->heard, count, CMTimeMake(me->sent, rate), NULL, &s);
    if (!r) [me->sounds addObject:(__bridge id)s];
    bool ok = !r && hand_over(me);
    if (s) CFRelease(s);
    if (b) CFRelease(b);
    if (!ok) say(why, me->w.error, @"some sound was refused");
    me->sent += count;
    return ok;
  }
}

bool otl_mac_sound_ends(void *p, char *why) {
  @autoreleasepool {
    OtlWriter *me = (__bridge OtlWriter *)p;
    me->all_sound = true;
    if (hand_over(me)) return true;
    say(why, me->w.error, @"some sound was refused");
    return false;
  }
}

bool otl_mac_finish(void *p, char *why) {
  @autoreleasepool {
    OtlWriter *me = (__bridge OtlWriter *)p;
    [me->video markAsFinished];
    me->all_sound = true;
    if (!ready(me, true, why)) return false;
    if (me->w.status == AVAssetWriterStatusWriting) {
      [me->w endSessionAtSourceTime:CMTimeMake(me->last + 1, me->fps)];
      dispatch_semaphore_t done = dispatch_semaphore_create(0);
      [me->w finishWritingWithCompletionHandler:^{
        dispatch_semaphore_signal(done);
      }];
      dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
    }
    if (me->w.status == AVAssetWriterStatusCompleted) return true;
    say(why, me->w.error, @"it did not end well");
    return false;
  }
}

void otl_mac_writer_free(void *p) {
  @autoreleasepool {
    OtlWriter *me = CFBridgingRelease(p);
    if (me->w.status == AVAssetWriterStatusWriting) [me->w cancelWriting];
    if (me->w.status != AVAssetWriterStatusCompleted) [NSFileManager.defaultManager removeItemAtURL:me->path error:nil];
  }
}

// --- Staying awake ---------------------------------------------------------------------------

// Also keeps macOS from slowing the app down while nobody looks at it.
void *otl_mac_awake(void) {
  @autoreleasepool {
    NSActivityOptions how = NSActivityUserInitiated | NSActivityIdleSystemSleepDisabled;
    return (void *)CFBridgingRetain([NSProcessInfo.processInfo beginActivityWithOptions:how reason:@"Something long is being made"]);
  }
}

void otl_mac_awake_end(void *p) {
  @autoreleasepool {
    [NSProcessInfo.processInfo endActivity:CFBridgingRelease(p)];
  }
}

// --- Reading ---------------------------------------------------------------------------------

@interface OtlReader : NSObject {
 @public
  AVAsset *all;
  AVAssetTrack *track;
  OSType kind;
  AVAssetReader *r;
  AVAssetReaderTrackOutput *from;
  CMSampleBufferRef held;
  // When the last picture was, and how often it was begun again after a damaged one.
  CMTime last;
  int again;
  NSURL *link;
}
@end
@implementation OtlReader
// Begins to read, from this moment on.
- (bool)begin:(CMTime)start why:(char *)why {
  NSError *e = nil;
  r = [AVAssetReader assetReaderWithAsset:all error:&e];
  if (!r) return say(why, e, @"no reader"), false;
  from = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:track outputSettings:@{(id)kCVPixelBufferPixelFormatTypeKey : @(kind)}];
  from.alwaysCopiesSampleData = NO;
  if (![r canAddOutput:from]) return say(why, nil, @"It can't be decoded."), false;
  [r addOutput:from];
  if (CMTIME_IS_VALID(start)) r.timeRange = CMTimeRangeMake(start, kCMTimePositiveInfinity);
  if (![r startReading]) return say(why, r.error, @"It can't be decoded."), false;
  return true;
}

// macOS stops at a damaged picture. The next one that needs no other is where it can go on.
- (bool)goOn:(char *)why {
  if (!track.canProvideSampleCursors || again++ > 200) return false;
  AVSampleCursor *c = CMTIME_IS_VALID(last) ? [track makeSampleCursorWithPresentationTimeStamp:last] : [track makeSampleCursorAtFirstSampleInDecodeOrder];
  while (c && [c stepInDecodeOrderByCount:1] == 1) {
    CMTime at = c.presentationTimeStamp;
    if (!c.currentSampleSyncInfo.sampleIsFullSync || (CMTIME_IS_VALID(last) && CMTimeCompare(at, last) <= 0)) continue;
    // Should this one be damaged too, the search goes on after it.
    last = at;
    return [self begin:at why:why];
  }
  return false;
}

- (void)dealloc {
  if (held) CFRelease(held);
  if (link) [NSFileManager.defaultManager removeItemAtURL:link error:nil];
}
@end

typedef struct {
  int64_t frames;
  double fps;
  int w, h, tracks;
  // How far the pictures have to be turned to be upright, clockwise in degrees.
  int turn;
  // For HDR the number that standards give its brightness curve, else 0.
  int curve;
} OtlVideo;

// Which kind of HDR a video is: 18 is HLG, 16 is PQ.
static int curve_of(AVAssetTrack *t) {
  CMFormatDescriptionRef f = (__bridge CMFormatDescriptionRef)t.formatDescriptions.firstObject;
  CFStringRef c = f ? CMFormatDescriptionGetExtension(f, kCMFormatDescriptionExtension_TransferFunction) : NULL;
  if (!c) return 0;
  if (CFEqual(c, kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG)) return 18;
  return CFEqual(c, kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ) ? 16 : 0;
}

static NSArray<AVAssetTrack *> *tracks_of(AVAsset *a) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  return [a tracksWithMediaType:AVMediaTypeVideo];
#pragma clang diagnostic pop
}

// Opens video `at` of a file. With `lenses`, only HEVC videos count, as in an Osmo clip.
void *otl_mac_reader(const char *path, int at, bool lenses, OtlVideo *out, char *why) {
  @autoreleasepool {
    OtlReader *me = [OtlReader new];
    NSURL *url = [NSURL fileURLWithPath:@(path)];
    if (![NSFileManager.defaultManager isReadableFileAtPath:url.path]) return say(why, nil, @"The file is not there."), NULL;
    // macOS goes by the ending, and doesn't know .OSV, which is an MP4.
    if ([url.pathExtension caseInsensitiveCompare:@"osv"] == NSOrderedSame) {
      NSURL *as = [[NSURL fileURLWithPath:NSTemporaryDirectory()] URLByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingString:@".mp4"]];
      NSError *e = nil;
      if (![NSFileManager.defaultManager createSymbolicLinkAtURL:as withDestinationURL:url error:&e]) return say(why, e, @"no link"), NULL;
      me->link = url = as;
    }
    AVURLAsset *a = [AVURLAsset URLAssetWithURL:url options:@{AVURLAssetPreferPreciseDurationAndTimingKey : @YES}];
    NSMutableArray<AVAssetTrack *> *found = [NSMutableArray new];
    for (AVAssetTrack *t in tracks_of(a)) {
      CMFormatDescriptionRef f = (__bridge CMFormatDescriptionRef)t.formatDescriptions.firstObject;
      FourCharCode c = f ? CMFormatDescriptionGetMediaSubType(f) : 0;
      if (!lenses || c == kCMVideoCodecType_HEVC || c == 'hev1') [found addObject:t];
    }
    out->tracks = (int)found.count;
    if (at >= (int)found.count) return say(why, nil, @"No video was found in it."), NULL;
    AVAssetTrack *t = found[at];
    out->w = (int)lround(t.naturalSize.width), out->h = (int)lround(t.naturalSize.height);
    out->fps = t.nominalFrameRate > 0 ? t.nominalFrameRate : 30;
    out->frames = llround(CMTimeGetSeconds(t.timeRange.duration) * out->fps);
    // Only a player turns a video that was filmed upright.
    CGAffineTransform m = t.preferredTransform;
    out->turn = (int)lround(atan2(m.b, m.a) * 180 / M_PI);
    // HDR comes as it is stored, and the engine turns it into ordinary colours.
    out->curve = curve_of(t);
    OSType kind = out->curve ? kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange : kCVPixelFormatType_32BGRA;
    me->all = a, me->track = t, me->kind = kind, me->last = kCMTimeInvalid;
    if (![me begin:kCMTimeInvalid why:why]) return NULL;
    return (void *)CFBridgingRetain(me);
  }
}

// Goes to the next picture. 1 when there is one, 0 at the end, -1 when something went wrong.
int otl_mac_next(void *p, double *at, char *why) {
  @autoreleasepool {
    OtlReader *me = (__bridge OtlReader *)p;
    for (;;) {
      if (me->held) CFRelease(me->held);
      me->held = [me->from copyNextSampleBuffer];
      if (!me->held) {
        if (me->r.status == AVAssetReaderStatusCompleted) return 0;
        // A disk that was pulled out is no damaged picture.
        NSError *e = me->r.error;
        if (e.code == AVErrorDecodeFailed && [me goOn:why]) continue;
        return say(why, e, @"it stopped"), -1;
      }
      if (!CMSampleBufferGetImageBuffer(me->held)) continue;
      me->last = CMSampleBufferGetPresentationTimeStamp(me->held);
      *at = CMTimeGetSeconds(me->last);
      return 1;
    }
  }
}

// Copies the current picture as BGRA. For HDR, first its brightness and then its colour at half
// size, two bytes a value.
bool otl_mac_copy(void *p, uint8_t *to, int w, int h) {
  OtlReader *me = (__bridge OtlReader *)p;
  CVImageBufferRef b = me->held ? CMSampleBufferGetImageBuffer(me->held) : NULL;
  if (!b || CVPixelBufferGetWidth(b) < (size_t)w || CVPixelBufferGetHeight(b) < (size_t)h) return false;
  if (CVPixelBufferLockBaseAddress(b, kCVPixelBufferLock_ReadOnly)) return false;
  if (CVPixelBufferIsPlanar(b)) {
    for (int part = 0; part < 2; part++) {
      const uint8_t *from = CVPixelBufferGetBaseAddressOfPlane(b, part);
      size_t row = CVPixelBufferGetBytesPerRowOfPlane(b, part);
      for (int y = 0; y < (part ? h / 2 : h); y++, to += (size_t)w * 2) memcpy(to, from + y * row, (size_t)w * 2);
    }
  } else {
    const uint8_t *from = CVPixelBufferGetBaseAddress(b);
    size_t row = CVPixelBufferGetBytesPerRow(b);
    for (int y = 0; y < h; y++) memcpy(to + (size_t)y * w * 4, from + y * row, (size_t)w * 4);
  }
  CVPixelBufferUnlockBaseAddress(b, kCVPixelBufferLock_ReadOnly);
  return true;
}

void otl_mac_reader_free(void *p) {
  @autoreleasepool {
    OtlReader *me = CFBridgingRelease(p);
    [me->r cancelReading];
  }
}

// --- Opus ------------------------------------------------------------------------------------

typedef struct {
  AudioConverterRef c;
  int channels;
  const void *packet;
  UInt32 size;
  AudioStreamPacketDescription d;
} OtlOpus;

void *otl_mac_opus(int channels, int frames) {
  AudioStreamBasicDescription from = {0}, to = {0};
  from.mSampleRate = to.mSampleRate = 48000;
  from.mFormatID = kAudioFormatOpus;
  from.mFramesPerPacket = frames;
  from.mChannelsPerFrame = to.mChannelsPerFrame = channels;
  to.mFormatID = kAudioFormatLinearPCM;
  to.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked;
  to.mBytesPerPacket = to.mBytesPerFrame = 4 * channels;
  to.mFramesPerPacket = 1;
  to.mBitsPerChannel = 32;
  AudioConverterRef c = NULL;
  if (AudioConverterNew(&from, &to, &c)) return NULL;
  OtlOpus *me = calloc(1, sizeof *me);
  me->c = c, me->channels = channels;
  return me;
}

static OSStatus one_packet(AudioConverterRef c, UInt32 *n, AudioBufferList *l, AudioStreamPacketDescription **d, void *user) {
  OtlOpus *me = user;
  if (!me->packet) {
    // Nothing now, but more may come.
    *n = 0;
    return 'wait';
  }
  l->mBuffers[0].mData = (void *)me->packet;
  l->mBuffers[0].mDataByteSize = me->size;
  l->mBuffers[0].mNumberChannels = me->channels;
  me->d = (AudioStreamPacketDescription){0, 0, me->size};
  if (d) *d = &me->d;
  *n = 1;
  me->packet = NULL;
  return noErr;
}

// Decodes one packet into `out`, which has room for `room` frames. Returns how many there are.
int otl_mac_opus_feed(void *p, const uint8_t *packet, int size, float *out, int room) {
  OtlOpus *me = p;
  me->packet = packet, me->size = size;
  AudioBufferList l = {1, {{me->channels, room * me->channels * 4, out}}};
  UInt32 n = room;
  AudioConverterFillComplexBuffer(me->c, one_packet, me, &n, &l, NULL);
  me->packet = NULL;
  return n;
}

void otl_mac_opus_free(void *p) {
  OtlOpus *me = p;
  AudioConverterDispose(me->c);
  free(me);
}

// --- Speakers --------------------------------------------------------------------------------

enum { PARTS = 8 };
typedef struct {
  AudioQueueRef q;
  AudioQueueBufferRef part[PARTS];
  dispatch_semaphore_t free;
  pthread_mutex_t lock;
  bool busy[PARTS];
  int64_t ahead;
  int room;
  // Pairs that pass by on the way from the system to the ear.
  double way;
} OtlOut;

static bool ask(AudioObjectID who, AudioObjectPropertySelector what, AudioObjectPropertyScope scope, void *to, UInt32 size) {
  AudioObjectPropertyAddress a = {what, scope, kAudioObjectPropertyElementMain};
  return AudioObjectGetPropertyData(who, &a, 0, NULL, &size, to) == noErr;
}

// Seconds sound takes from the system to the ear. With Bluetooth headphones that is much longer
// than our own queue.
static double way_out(void) {
  AudioDeviceID d = kAudioObjectUnknown;
  Float64 rate = 0;
  if (!ask(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal, &d, sizeof d) || d == kAudioObjectUnknown) return 0;
  if (!ask(d, kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal, &rate, sizeof rate) || rate <= 0) return 0;
  const AudioObjectPropertySelector parts[] = {kAudioDevicePropertyLatency, kAudioDevicePropertySafetyOffset, kAudioDevicePropertyBufferFrameSize};
  double sum = 0;
  for (int i = 0; i < 3; i++) {
    UInt32 v = 0;
    if (ask(d, parts[i], kAudioObjectPropertyScopeOutput, &v, sizeof v)) sum += v;
  }
  return fmin(sum / rate, 1);
}

static void played(void *user, AudioQueueRef q, AudioQueueBufferRef b) {
  OtlOut *me = user;
  pthread_mutex_lock(&me->lock);
  for (int i = 0; i < PARTS; i++)
    if (me->part[i] == b) me->busy[i] = false;
  me->ahead -= b->mAudioDataByteSize / 4;
  pthread_mutex_unlock(&me->lock);
  dispatch_semaphore_signal(me->free);
}

void otl_mac_out_free(void *p) {
  OtlOut *me = p;
  // Waits for the last call of `played`.
  AudioQueueStop(me->q, true);
  AudioQueueDispose(me->q, true);
  // A semaphore must not end below where it began.
  for (int i = 0; i < PARTS; i++) dispatch_semaphore_signal(me->free);
  me->free = nil;
  pthread_mutex_destroy(&me->lock);
  free(me);
}

void *otl_mac_out(int rate, int room) {
  OtlOut *me = calloc(1, sizeof *me);
  me->room = room;
  me->way = way_out() * rate;
  me->free = dispatch_semaphore_create(PARTS);
  pthread_mutex_init(&me->lock, NULL);
  AudioStreamBasicDescription d = pcm16(rate);
  if (AudioQueueNewOutput(&d, played, me, NULL, NULL, 0, &me->q)) {
    me->free = nil;
    pthread_mutex_destroy(&me->lock);
    free(me);
    return NULL;
  }
  bool ok = true;
  for (int i = 0; i < PARTS; i++) ok = ok && !AudioQueueAllocateBuffer(me->q, room * 4, &me->part[i]);
  if (!ok || AudioQueueStart(me->q, NULL)) return otl_mac_out_free(me), NULL;
  return me;
}

double otl_mac_ahead(void *p) {
  OtlOut *me = p;
  pthread_mutex_lock(&me->lock);
  int64_t n = me->ahead;
  pthread_mutex_unlock(&me->lock);
  return n + me->way;
}

// Waits for room, two seconds at most. `count` is no more than the room given at the start.
bool otl_mac_play(void *p, const int16_t *pcm, int count) {
  OtlOut *me = p;
  if (dispatch_semaphore_wait(me->free, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC))) return false;
  pthread_mutex_lock(&me->lock);
  int i = 0;
  while (me->busy[i]) i++;
  me->busy[i] = true;
  me->ahead += count;
  AudioQueueBufferRef b = me->part[i];
  pthread_mutex_unlock(&me->lock);
  memcpy(b->mAudioData, pcm, count * 4);
  b->mAudioDataByteSize = count * 4;
  return AudioQueueEnqueueBuffer(me->q, b, 0, NULL) == noErr;
}
