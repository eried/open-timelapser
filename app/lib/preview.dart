/// The live picture. Drag to look around, scroll to zoom.
library;

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'engine.dart';
import 'panels.dart' show changes, keyHere;
import 'session.dart';
import 'style.dart';

class Preview extends StatefulWidget {
  const Preview(this.session, {super.key});
  final Session session;
  @override
  State<Preview> createState() => _PreviewState();
}

class _PreviewState extends State<Preview> {
  int? _texture;
  Size _asked = Size.zero;
  Timer? _resize;
  Timer? _wheel;
  Timer? _wait;
  bool _slow = false;

  /// Where the view is heading while a finger or the mouse is down.
  double _yaw = 0, _pitch = 0, _fov = 80;
  double _startFov = 80, _pinch = 1;

  /// Whether the view turned since the press, and how far the pointer went before it did.
  bool _turned = false;
  Offset _pull = Offset.zero;

  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    _wait = Timer(const Duration(milliseconds: 600), () => setState(() => _slow = true));
    s.engine.texture().then((v) {
      if (mounted) setState(() => _texture = v);
    });
  }

  @override
  void dispose() {
    _resize?.cancel();
    _wheel?.cancel();
    _wait?.cancel();
    _holding?.cancel();
    super.dispose();
  }

  /// Fingers on the picture, and the wait until one that stays where it is counts as holding it.
  int _down = 0;
  Timer? _holding;

  /// The picture is held, and shows the photo as it was taken.
  bool _untouched = false;

  void _press(PointerDownEvent e) {
    _holding?.cancel();
    if (++_down > 1 || e.buttons != kPrimaryButton) return _release();
    if (s.status.value.recording || s.following.value || s.compare['mode'] != 'off') return;
    _holding = Timer(const Duration(milliseconds: 500), () {
      if (!mounted || _turned || s.model == null) return;
      if (onPhone) HapticFeedback.selectionClick();
      // Its divider is beside the picture, so all of it is the other side.
      s.run('compare', {
        'how': {'mode': 'before', 'at': -0.1},
      });
      setState(() => _untouched = true);
    });
  }

  void _lift(PointerEvent _) {
    _down = math.max(0, _down - 1);
    _release();
  }

  void _release() {
    _holding?.cancel();
    if (!_untouched || !mounted) return;
    s.run('compare', {'how': s.compare});
    setState(() => _untouched = false);
  }

  double _aspect(Model m) => switch (m.view['projection']) {
    'full' => 2,
    'planet' => 1,
    _ => num_(m.view['aspect'], 9 / 16),
  };

  void _ask(Size pixels) {
    if (pixels == _asked) return;
    final first = _asked == Size.zero;
    _asked = pixels;
    _resize?.cancel();
    Future<void> send() async {
      final (w, h) = (pixels.width.round(), pixels.height.round());
      await s.engine.room(w, h);
      if (mounted) s.run('size', {'w': w, 'h': h});
    }

    if (first) {
      scheduleMicrotask(send);
    } else {
      _resize = Timer(const Duration(milliseconds: 120), send);
    }
  }

  void _take() {
    final n = s.engine.status();
    _yaw = n.yaw;
    _pitch = n.pitch;
    _fov = n.fov;
  }

  void _start(ScaleStartDetails d) {
    _take();
    _startFov = _fov;
    _pinch = 1;
    _turned = false;
    _pull = Offset.zero;
  }

  void _update(ScaleUpdateDetails d, Size box, Model m) {
    if (m.view['projection'] == 'full' || _untouched) return;
    if (s.following.value) {
      s.nudge(d.focalPointDelta.dx / box.longestSide, d.focalPointDelta.dy / box.longestSide, d.scale / _pinch);
      _pinch = d.scale;
      return;
    }
    // A hand is never quite still, and a click is no change.
    _pull += d.focalPointDelta;
    if (!_turned && d.pointerCount < 2 && _pull.distance < (onPhone ? 8 : 3)) return;
    _turned = true;
    final by = _pull;
    _pull = Offset.zero;
    // The picked spot stays under the finger.
    final per = _fov / box.longestSide;
    final c = math.cos(_pitch * math.pi / 180);
    // Upside down, sideways is the other way around.
    _yaw -= by.dx * per / (c < 0 ? math.min(-0.25, c) : math.max(0.25, c));
    // A 360 view goes on over the top and comes down the other side.
    final far = m.is360 ? 720.0 : 90.0;
    _pitch = (_pitch + by.dy * per).clamp(-far, far);
    if (d.scale != 1) _fov = (_startFov / d.scale).clamp(2, 170);
    s.look(_yaw, _pitch, _fov);
  }

  void _scroll(PointerSignalEvent e, Model m) {
    if (e is! PointerScrollEvent || m.view['projection'] == 'full') return;
    GestureBinding.instance.pointerSignalResolver.register(e, (_) {
      _take();
      s.look(_yaw, _pitch, (_fov * math.pow(1.0018, e.scrollDelta.dy)).clamp(2, 170).toDouble());
      // A wheel has no letting go. Paused, the zoom stays until play or Back to the move;
      // playing, the view goes back to the move once the wheel rests.
      _wheel?.cancel();
      _wheel = Timer(const Duration(milliseconds: 600), () {
        final m = s.model;
        final moves = m != null && (m.keys.isNotEmpty || m.takes.any((t) => t.enabled));
        if (!moves || s.status.value.playing) s.lookEnded();
      });
    });
  }

  @override
  Widget build(BuildContext context) {
    final m = s.model;
    if (m == null) return const SizedBox();
    final aspect = _aspect(m);
    return Center(
      child: AspectRatio(
        aspectRatio: aspect,
        child: LayoutBuilder(
          builder: (context, c) {
            final box = c.biggest;
            final dpr = MediaQuery.devicePixelRatioOf(context);
            // Even sizes, and never more than 4K.
            var k = math.min(dpr, 3840 / box.longestSide);
            // A phone draws about a million pixels fast enough to play smoothly.
            if (onPhone) k = math.min(k, math.sqrt(1.0e6 / (box.width * box.height)));
            _ask(Size((box.width * k / 2).round() * 2, (box.height * k / 2).round() * 2));
            return Stack(
              fit: StackFit.expand,
              children: [
                Semantics(
                  label: 'Preview. Drag to look around, scroll to zoom, hold to see the untouched photo.',
                  child: Listener(
                    onPointerDown: _press,
                    onPointerUp: _lift,
                    onPointerCancel: _lift,
                    onPointerSignal: (e) => _scroll(e, m),
                    child: GestureDetector(
                      onScaleStart: _start,
                      onScaleUpdate: (d) => _update(d, box, m),
                      onScaleEnd: (_) {
                        if (_turned && !s.following.value) s.lookEnded();
                      },
                      child: ColoredBox(
                        color: Colors.black,
                        child: _texture == null ? const SizedBox() : Texture(textureId: _texture!, filterQuality: FilterQuality.medium),
                      ),
                    ),
                  ),
                ),
                if (s.compare['mode'] == 'split' || s.compare['mode'] == 'before') _divider(box),
                ValueListenableBuilder(valueListenable: s.status, builder: (context, st, _) => _badges(st, m)),
                ValueListenableBuilder(
                  valueListenable: s.showSteady,
                  builder: (context, on, _) => !on || s.frames == null || s.frames!.fixYaw.isEmpty
                      ? const SizedBox()
                      : Stack(
                          fit: StackFit.expand,
                          children: [
                            IgnorePointer(
                              child: ValueListenableBuilder(
                                valueListenable: s.status,
                                builder: (context, st, _) => CustomPaint(painter: SteadyTrail(s.frames!, st.photo, num_(m.view['fov'], 80))),
                              ),
                            ),
                            // A press on the ring shows where to switch it off. Drags go on to the picture.
                            Center(
                              child: Semantics(
                                button: true,
                                label: 'Settings of the correction',
                                child: MouseRegion(
                                  cursor: SystemMouseCursors.click,
                                  opaque: false,
                                  hitTestBehavior: HitTestBehavior.translucent,
                                  child: GestureDetector(behavior: HitTestBehavior.translucent, onTap: s.showCorrection, child: const SizedBox.square(dimension: 44)),
                                ),
                              ),
                            ),
                          ],
                        ),
                ),
                ValueListenableBuilder(
                  valueListenable: s.outlining,
                  builder: (context, on, _) => on ? Positioned.fill(child: Outliner(s, box)) : const SizedBox(),
                ),
                ValueListenableBuilder(
                  valueListenable: s.arranging,
                  builder: (context, on, _) => on && m.view['projection'] != 'full' ? Positioned.fill(child: _Arranger(s, box)) : const SizedBox(),
                ),
                ValueListenableBuilder(
                  valueListenable: s.peek,
                  builder: (context, i, _) => i == null || s.used(i) && m.inside(i) ? const SizedBox() : Positioned.fill(child: _peek(m, i, box.width, dpr)),
                ),
              ],
            );
          },
        ),
      ),
    );
  }

  /// Buttons over the picture stay small, so a tall video keeps its view.
  static final _small = FilledButton.styleFrom(
    padding: const EdgeInsets.symmetric(horizontal: 12),
    minimumSize: const Size(0, 32),
    textStyle: const TextStyle(fontSize: 12.5),
    visualDensity: VisualDensity.compact,
  );

  /// The handle follows the divider the engine draws, wherever it was set.
  Widget _divider(Size box) {
    final down = s.compare['down'] == true;
    final at = num_(s.compare['at'], 0.5);
    final handle = MouseRegion(
      cursor: down ? SystemMouseCursors.resizeUpDown : SystemMouseCursors.resizeLeftRight,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanUpdate: (d) {
          // From where it is by now: several moves can come before it is drawn again.
          final now = num_(s.compare['at'], 0.5);
          s.setCompare({...s.compare, 'at': (now + (down ? d.delta.dy / box.height : d.delta.dx / box.width)).clamp(0.02, 0.98)});
        },
        child: Center(
          child: Container(
            width: down ? 36 : 24,
            height: down ? 24 : 36,
            decoration: BoxDecoration(color: Tone.snow, borderRadius: BorderRadius.circular(5)),
            child: Icon(down ? Icons.drag_handle : Icons.drag_indicator, size: 18, color: Tone.dusk),
          ),
        ),
      ),
    );
    return down
        ? Positioned(top: box.height * at - 16, left: 0, right: 0, height: 32, child: handle)
        : Positioned(left: box.width * at - 16, top: 0, bottom: 0, width: 32, child: handle);
  }

  /// What is on the picture instead of the video, with a way back.
  Widget _tag(String words, String tip, VoidCallback close) => Positioned(
    left: 8,
    top: 8,
    right: 8,
    child: Align(
      alignment: Alignment.topLeft,
      child: Material(
        color: Tone.dusk.withValues(alpha: 0.85),
        borderRadius: BorderRadius.circular(14),
        child: Padding(
          padding: const EdgeInsets.only(left: 12),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            // Shrinks to its words, and never wider than the picture.
            children: [
              Flexible(
                child: Text(words, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 12.5)),
              ),
              IconButton(
                tooltip: tip,
                visualDensity: VisualDensity.compact,
                onPressed: close,
                icon: Icon(Icons.close, size: 16, color: Tone.lamp),
              ),
            ],
          ),
        ),
      ),
    ),
  );

  /// A few words on the picture, which never stand in the way of a drag.
  Widget _label(String words, {double? top, double? bottom}) => Positioned(
    left: 8,
    right: 8,
    top: top,
    bottom: bottom,
    child: IgnorePointer(
      child: Center(
        child: DecoratedBox(
          decoration: BoxDecoration(color: Tone.dusk.withValues(alpha: 0.85), borderRadius: BorderRadius.circular(6)),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Text(words, textAlign: TextAlign.center, style: const TextStyle(fontSize: 13)),
          ),
        ),
      ),
    ),
  );

  /// A photo that is not in the video, as it was taken. A press anywhere goes back to the video.
  Widget _peek(Model m, int i, double wide, double dpr) {
    void close() => s.peek.value = null;
    final words = 'Photo ${i + 1}, ${m.inside(i) ? 'left out' : 'trimmed off'}';
    return Stack(
      fit: StackFit.expand,
      children: [
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTapDown: (_) => close(),
          child: ColoredBox(
            color: Colors.black,
            child: Image.file(File(m.preview(i)), cacheWidth: math.max(1, (wide * dpr).round()), fit: BoxFit.contain, errorBuilder: (_, _, _) => const SizedBox()),
          ),
        ),
        // Beside the photo manager a phone's picture is too small for more than the words.
        wide < 220 ? _label(words, top: 8) : _tag(words, 'Back to the video', close),
      ],
    );
  }

  Widget _badges(Status st, Model m) {
    final moved = m.takes.any((t) => t.enabled) || m.keys.isNotEmpty;
    return Stack(
      children: [
        if (s.loading(st))
          Positioned.fill(
            child: ColoredBox(
              color: Tone.slate,
              // Said only when it takes a while; most of the time the picture is there at once.
              child: s.first != null
                  ? Image.file(File(s.first!), fit: BoxFit.fill, errorBuilder: (_, _, _) => const SizedBox())
                  : _slow
                  ? Center(child: Text('Loading the first photo', style: quiet))
                  : null,
            ),
          ),
        if (st.waiting ? 'Loading the song' : (onPhone ? s.working : null) case final doing?)
          Positioned(
            top: 10,
            left: 8,
            right: 8,
            child: IgnorePointer(
              child: Center(
                child: DecoratedBox(
                  decoration: BoxDecoration(color: Tone.dusk.withValues(alpha: 0.8), borderRadius: BorderRadius.circular(20)),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const SizedBox.square(dimension: 13, child: CircularProgressIndicator(strokeWidth: 1.8)),
                        const SizedBox(width: 10),
                        Flexible(
                          child: Text(doing, style: digits.copyWith(fontSize: 13), maxLines: 2),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        if (st.recording)
          Positioned.fill(
            child: IgnorePointer(
              child: DecoratedBox(
                decoration: BoxDecoration(border: Border.all(color: Tone.brake, width: 3)),
              ),
            ),
          ),
        if (st.looking && !st.recording && moved && !st.playing)
          Positioned(
            left: 8,
            right: 8,
            bottom: 10,
            child: Center(
              child: Wrap(
                spacing: 6,
                runSpacing: 6,
                alignment: WrapAlignment.center,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Tooltip(
                    message: 'You turned away from the camera move. This makes the new view part of it${shortcut('K')}.',
                    child: FilledButton(style: _small, onPressed: () => s.run('key_here'), child: Text(keyHere(s) ? 'Update keyframe' : 'Add keyframe')),
                  ),
                  Tooltip(
                    message: 'Drops the new view${shortcut('Esc')}. The camera goes on as it was.',
                    child: FilledButton.tonal(
                      style: _small.merge(FilledButton.styleFrom(backgroundColor: Tone.ridge, foregroundColor: Tone.snow)),
                      onPressed: s.stopLooking,
                      child: const Text('Cancel'),
                    ),
                  ),
                ],
              ),
            ),
          ),
        if (s.compare['mode'] case final mode when mode != 'off')
          _tag(
            'Comparing: ${switch (mode) {
              'split' => 'two photos',
              'difference' => 'difference',
              _ => 'before and after',
            }}',
            'Stop comparing',
            () => s.setCompare(const {'mode': 'off'}),
          ),
        if (_untouched) _label('The untouched photo', top: 10),
        if (s.compare['mode'] == 'before' && changes(m).isEmpty) _label('Nothing changed yet', bottom: 14),
      ],
    );
  }
}

/// The clock and the moon, each in a box that can be dragged anywhere and resized by its corner.
class _Arranger extends StatefulWidget {
  const _Arranger(this.s, this.box);
  final Session s;
  final Size box;

  @override
  State<_Arranger> createState() => _ArrangerState();
}

class _ArrangerState extends State<_Arranger> {
  /// While dragging: which one, where its box is now, and where it started.
  String? _what;
  Rect? _live, _from;
  double _size = 1;
  Offset _pull = Offset.zero;

  Session get s => widget.s;
  Size get box => widget.box;

  /// Where the engine draws them, each side 0 to 1 of the picture.
  Map<String, Rect> _boxes() {
    try {
      final r = s.engine.call('overlay_boxes', {'w': box.width.round(), 'h': box.height.round()}) as Map;
      return {
        for (final k in ['clock', 'moon', 'info'])
          if (r[k] case final List b) k: Rect.fromLTWH(num_(b[0]), num_(b[1]), num_(b[2]), num_(b[3])),
      };
    } on Object {
      return const {};
    }
  }

  /// The point the engine hangs a box from, so the box lands where it was put.
  /// Boxes on the left hang from their left edge, on the right from their right, in between from their middle.
  static List<double> anchor(Rect b) {
    final x = b.left < 0.34 ? b.left : (b.right > 0.66 ? b.right : b.center.dx);
    final y = b.top < 0.5 ? b.top : b.bottom;
    return [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
  }

  Rect _inside(Rect r) => Rect.fromLTWH(r.left.clamp(0.0, math.max(0.0, 1 - r.width)), r.top.clamp(0.0, math.max(0.0, 1 - r.height)), r.width, r.height);

  void _begin(String what, Rect b, bool sizing) {
    _what = what;
    _from = b;
    _live = b;
    _pull = Offset.zero;
    _size = num_(s.model!.fx['${what}_size'], 1);
    if (sizing) _size = -_size;
  }

  void _move(Offset d) {
    _pull += Offset(d.dx / box.width, d.dy / box.height);
    final f = _from!;
    final sizing = _size < 0;
    if (sizing) {
      // The top left corner stays; the far corner follows the pointer.
      final k = ((f.width + _pull.dx) / f.width).clamp(0.2 / -_size, 6 / -_size);
      _live = _inside(Rect.fromLTWH(f.left, f.top, f.width * k, f.height * k));
      s.edit({
        'fx': {'${_what}_size': -_size * k, '${_what}_xy': anchor(_live!)},
      }, label: '$_what size');
    } else {
      _live = _inside(f.shift(_pull));
      s.edit({
        'fx': {'${_what}_xy': anchor(_live!)},
      }, label: '$_what place');
    }
    setState(() {});
  }

  void _end() {
    s.settle();
    setState(() => _what = null);
  }

  @override
  Widget build(BuildContext context) {
    final boxes = _boxes();
    if (_what != null && _live != null) boxes[_what!] = _live!;
    return Stack(
      children: [
        // Apps for tall videos put their own buttons and words there. Only shown here, never in the video.
        if (box.height > box.width)
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            height: box.height * 0.2,
            child: IgnorePointer(
              child: ColoredBox(
                color: Colors.black.withValues(alpha: 0.35),
                child: const Center(
                  child: Text('Covered on phones', textAlign: TextAlign.center, style: TextStyle(fontSize: 11.5, color: Colors.white70)),
                ),
              ),
            ),
          ),
        for (final MapEntry(key: what, value: b) in boxes.entries) ..._frame(what, b),
      ],
    );
  }

  List<Widget> _frame(String what, Rect b) {
    final r = Rect.fromLTWH(b.left * box.width, b.top * box.height, b.width * box.width, b.height * box.height).inflate(4);
    final (name, words) = switch (what) {
      'clock' => s.model?.fx['clock'] == true ? ('Clock', 'clock') : ('Place', 'place'),
      'moon' => ('Moon', 'moon'),
      _ => ('Information', 'information'),
    };
    // The corner is as large as a fingertip where there are fingers, mostly outside the box, and
    // always on the picture. What is seen of it stays small.
    final reach = onPhone ? 40.0 : 14.0;
    final inner = onPhone ? 12.0 : 7.0;
    final grip = Offset(math.min(r.right - inner, box.width - reach), math.min(r.bottom - inner, box.height - reach));
    return [
      Positioned.fromRect(
        rect: r,
        child: Tooltip(
          message: 'Drag to move the $words',
          child: MouseRegion(
            cursor: SystemMouseCursors.move,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onPanStart: (_) => _begin(what, b, false),
              onPanUpdate: (d) => _move(d.delta),
              onPanEnd: (_) => _end(),
              child: Container(
                decoration: BoxDecoration(
                  border: Border.all(color: Tone.lamp.withValues(alpha: _what == what ? 1 : 0.7)),
                  borderRadius: BorderRadius.circular(3),
                ),
              ),
            ),
          ),
        ),
      ),
      Positioned(
        left: r.left,
        // Below the box when there is no room above it.
        top: r.top < 20 ? r.bottom + 3 : r.top - 18,
        child: IgnorePointer(
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
            decoration: BoxDecoration(color: Tone.lamp, borderRadius: BorderRadius.circular(3)),
            child: Text(
              name,
              style: TextStyle(fontSize: 10.5, color: onLamp, fontWeight: FontWeight.w600),
            ),
          ),
        ),
      ),
      Positioned(
        left: grip.dx,
        top: grip.dy,
        child: Tooltip(
          message: 'Drag to resize the $words',
          child: MouseRegion(
            cursor: SystemMouseCursors.resizeDownRight,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onPanStart: (_) => _begin(what, b, true),
              onPanUpdate: (d) => _move(d.delta),
              onPanEnd: (_) => _end(),
              child: SizedBox.square(
                dimension: reach,
                child: Stack(
                  clipBehavior: Clip.none,
                  children: [
                    Positioned(
                      left: r.right - 7 - grip.dx,
                      top: r.bottom - 7 - grip.dy,
                      width: 14,
                      height: 14,
                      child: DecoratedBox(
                        decoration: BoxDecoration(
                          color: Tone.lamp,
                          border: Border.all(color: Tone.dusk, width: 2),
                          borderRadius: BorderRadius.circular(3),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    ];
  }
}

/// How each photo is turned to steady it: a trail of the last photos' turns around the
/// centre, ten times larger, with the current one as a ring and its roll as a tick.
class SteadyTrail extends CustomPainter {
  SteadyTrail(this.f, this.photo, this.fov);
  final Frames f;
  final double photo, fov;
  static const zoom = 10.0, length = 40;

  /// Never "-0.00".
  static String deg(double v) => '${((v * 100).round() / 100 + 0.0).toStringAsFixed(2)}°';

  @override
  void paint(Canvas canvas, Size size) {
    final n = f.fixYaw.length;
    if (n == 0) return;
    final now = photo.round().clamp(0, n - 1);
    final c = size.center(Offset.zero);
    final px = size.width / fov * zoom;
    Offset at(int i) => c + Offset(f.fixYaw[i] - f.fixYaw[now], -(f.fixPitch[i] - f.fixPitch[now])) * px;
    // The picture shows through.
    canvas.saveLayer(Offset.zero & size, Paint()..color = Colors.white.withValues(alpha: 0.55));
    final line = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5
      ..strokeCap = StrokeCap.round;
    for (var i = math.max(1, now - length); i <= now; i++) {
      final fade = 1 - (now - i) / length;
      line.color = Tone.lamp.withValues(alpha: 0.15 + 0.85 * fade);
      canvas.drawLine(at(i - 1), at(i), line);
      if (!f.used[i]) canvas.drawCircle(at(i), 2.5, Paint()..color = Tone.brake.withValues(alpha: fade));
    }
    // The current photo, and which way it is rolled.
    final ring = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2
      ..color = Tone.snow;
    canvas.drawCircle(c, 9, ring);
    final r = f.fixRoll[now] * zoom * math.pi / 180;
    canvas.drawLine(c + Offset(math.sin(r), -math.cos(r)) * 9, c + Offset(math.sin(r), -math.cos(r)) * 18, ring);
    final text = TextPainter(
      text: TextSpan(
        text: 'Sideways ${deg(f.fixYaw[now])}\nUp ${deg(f.fixPitch[now])}\nRoll ${deg(f.fixRoll[now])}',
        style: digits.copyWith(fontSize: 11, height: 1.3, color: Tone.snow, shadows: const [Shadow(blurRadius: 3), Shadow(blurRadius: 3)]),
      ),
      textAlign: TextAlign.center,
      textDirection: TextDirection.ltr,
    )..layout();
    // Under the ring, one line each, so nothing moves when a number grows.
    text.paint(canvas, Offset(c.dx - text.width / 2, math.min(c.dy + 22, size.height - text.height - 4)));
    canvas.restore();
  }

  @override
  bool shouldRepaint(SteadyTrail old) => old.photo != photo || old.f != f || old.fov != fov;
}

/// Draws the mount's outline on the preview: a click adds a corner, a corner can be dragged,
/// a double click or Done finishes.
class Outliner extends StatefulWidget {
  const Outliner(this.s, this.box, {super.key});
  final Session s;
  final Size box;
  @override
  State<Outliner> createState() => _OutlinerState();
}

class _OutlinerState extends State<Outliner> {
  /// The corner being dragged, and where it is now on the picture.
  int? _drag;
  Offset _at = Offset.zero;

  Session get s => widget.s;
  Size get box => widget.box;

  List corners() => List.of((s.model?.fx['mount_outline'] as List?) ?? const []);

  /// Where the engine shows each corner, in pixels of the box; null when off the picture.
  List<Offset?> _spots() {
    try {
      final r = s.engine.call('outline_spots') as List;
      return [for (final p in r) p is List ? Offset(num_(p[0]) * box.width, num_(p[1]) * box.height) : null];
    } on Object {
      return const [];
    }
  }

  List? _point(Offset p) {
    try {
      return s.engine.call('point_at', {'x': p.dx / box.width, 'y': p.dy / box.height}) as List?;
    } on Object {
      return null;
    }
  }

  void _save(List c) => s.edit({
    'fx': {'mount_outline': c},
  }, label: 'outline');

  void _add(Offset p) {
    final d = _point(p);
    if (d != null) _save([...corners(), d]);
  }

  /// The nearest corner within reach of a finger.
  int? _near(List<Offset?> spots, Offset p) {
    int? best;
    var far = 18.0;
    for (var i = 0; i < spots.length; i++) {
      final d = spots[i] == null ? double.infinity : (spots[i]! - p).distance;
      if (d < far) (best, far) = (i, d);
    }
    return best;
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder(
      valueListenable: s.status,
      builder: (context, _, _) {
        final spots = _spots();
        if (_drag != null && _drag! < spots.length) spots[_drag!] = _at;
        return Stack(
          children: [
            Positioned.fill(
              child: GestureDetector(
                key: const Key('outliner'),
                behavior: HitTestBehavior.opaque,
                // A corner is picked where the finger went down, not where the drag was noticed.
                dragStartBehavior: DragStartBehavior.down,
                onTapUp: (d) => _add(d.localPosition),
                onDoubleTap: s.endOutline,
                onPanStart: (d) {
                  final i = _near(spots, d.localPosition);
                  if (i != null) {
                    setState(() {
                      _drag = i;
                      _at = d.localPosition;
                    });
                  }
                },
                onPanUpdate: (d) {
                  if (_drag != null) setState(() => _at = d.localPosition);
                },
                onPanEnd: (_) {
                  final i = _drag;
                  setState(() => _drag = null);
                  final p = i == null ? null : _point(_at);
                  if (p == null) return;
                  final c = corners();
                  if (i! < c.length) {
                    c[i] = p;
                    _save(c);
                  }
                },
                child: MouseRegion(
                  cursor: SystemMouseCursors.precise,
                  child: CustomPaint(painter: _OutlinePaint(spots)),
                ),
              ),
            ),
            Positioned(
              left: 8,
              right: 8,
              top: 8,
              child: Center(
                child: Material(
                  color: Colors.black.withValues(alpha: 0.7),
                  borderRadius: BorderRadius.circular(8),
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(12, 6, 6, 6),
                    child: Wrap(
                      crossAxisAlignment: WrapCrossAlignment.center,
                      spacing: 8,
                      runSpacing: 4,
                      children: [
                        Text(
                          onPhone ? 'Tap around the mount. Drag a corner to move it.' : 'Click around the mount. Drag a corner to move it. Double-click to finish.',
                          style: const TextStyle(fontSize: 12.5),
                        ),
                        if (spots.isNotEmpty) TextButton(onPressed: () => _save(corners()..removeLast()), child: const Text('Undo corner')),
                        FilledButton(onPressed: s.endOutline, child: const Text('Done')),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

class _OutlinePaint extends CustomPainter {
  _OutlinePaint(this.spots);
  final List<Offset?> spots;

  @override
  void paint(Canvas c, Size size) {
    final shown = spots.whereType<Offset>().toList();
    if (shown.length >= 2) {
      final path = Path()..addPolygon(shown, shown.length >= 3);
      c.drawPath(
        path,
        Paint()
          ..color = Colors.black54
          ..style = PaintingStyle.stroke
          ..strokeWidth = 4,
      );
      c.drawPath(
        path,
        Paint()
          ..color = const Color(0xFFF3AE4B)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2,
      );
    }
    for (final p in shown) {
      c.drawCircle(p, 7, Paint()..color = Colors.black54);
      c.drawCircle(p, 5, Paint()..color = const Color(0xFFF3AE4B));
    }
  }

  @override
  bool shouldRepaint(_OutlinePaint old) => true;
}
