/// The live picture. Drag to look around, scroll to zoom.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'panels.dart' show changes, keyHere, spots;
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

  /// Where the view is heading while a finger or the mouse is down.
  double _yaw = 0, _pitch = 0, _fov = 80;
  double _startFov = 80;
  double _split = 0.5;

  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    s.engine.texture().then((v) {
      if (mounted) setState(() => _texture = v);
    });
  }

  @override
  void dispose() {
    _resize?.cancel();
    super.dispose();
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
    void send() => s.run('size', {'w': pixels.width.round(), 'h': pixels.height.round()});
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
  }

  void _update(ScaleUpdateDetails d, Size box, Model m) {
    if (m.view['projection'] == 'full') return;
    // The picked spot stays under the finger.
    final per = _fov / box.longestSide;
    _yaw -= d.focalPointDelta.dx * per / math.max(0.25, math.cos(_pitch * math.pi / 180));
    _pitch = (_pitch + d.focalPointDelta.dy * per).clamp(-90, 90);
    if (d.scale != 1) _fov = (_startFov / d.scale).clamp(15, 140);
    s.look(_yaw, _pitch, _fov);
  }

  void _scroll(PointerSignalEvent e, Model m) {
    if (e is! PointerScrollEvent || m.view['projection'] == 'full') return;
    GestureBinding.instance.pointerSignalResolver.register(e, (_) {
      _take();
      s.look(_yaw, _pitch, (_fov * math.pow(1.0012, e.scrollDelta.dy)).clamp(15, 140).toDouble());
      _resize?.cancel();
      _resize = Timer(const Duration(milliseconds: 350), s.lookEnded);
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
            final k = math.min(dpr, 3840 / box.longestSide);
            _ask(Size((box.width * k / 2).round() * 2, (box.height * k / 2).round() * 2));
            return Stack(
              fit: StackFit.expand,
              children: [
                Semantics(
                  label: 'Preview. Drag to look around, scroll to zoom.',
                  child: Listener(
                    onPointerSignal: (e) => _scroll(e, m),
                    child: GestureDetector(
                      onScaleStart: _start,
                      onScaleUpdate: (d) => _update(d, box, m),
                      onScaleEnd: (_) => s.lookEnded(),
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
                  valueListenable: s.arranging,
                  builder: (context, on, _) => on && m.raw['view']?['projection'] != 'full'
                      ? Stack(
                          children: [if (m.fx['clock'] == true || '${m.fx['place'] ?? ''}'.trim().isNotEmpty) _mover(box, 'clock'), if (m.fx['moon'] == true) _mover(box, 'moon')],
                        )
                      : const SizedBox(),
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

  /// Where a snapping spot is, as the engine places it.
  static Offset spotAt(String c, Size box) {
    final m = math.min(box.width, box.height) * 0.06;
    final (x, y) = (m / box.width, m / box.height);
    final bottom = box.height > box.width ? 0.80 : 1 - y;
    return Offset(c.endsWith('left') ? x : (c.endsWith('right') ? 1 - x : 0.5), c.startsWith('top') ? y : bottom);
  }

  Offset? _dragging;

  /// A handle to drag the clock or the moon. It snaps to the spots when let go near one.
  Widget _mover(Size box, String what) {
    final fx = s.model!.fx;
    Offset where() {
      final xy = fx['${what}_xy'];
      if (xy is List) return Offset(num_(xy[0]), num_(xy[1]));
      final at = spotAt('${fx['${what}_at']}', box);
      // The moon sitting with the clock is drawn next to it.
      if (what == 'moon' && fx['moon_at'] == fx['clock_at'] && fx['clock_xy'] == null && fx['clock'] == true) {
        return at + Offset(0, at.dy < 0.5 ? 0.14 : -0.16);
      }
      return at;
    }

    final p = _dragging != null && _moving == what ? _dragging! : where();
    return Positioned(
      left: p.dx * box.width - 14,
      top: p.dy * box.height - 14,
      child: MouseRegion(
        cursor: SystemMouseCursors.move,
        child: GestureDetector(
          onPanStart: (_) => setState(() {
            _moving = what;
            _dragging = where();
          }),
          onPanUpdate: (d) => setState(() {
            final n = _dragging! + Offset(d.delta.dx / box.width, d.delta.dy / box.height);
            _dragging = Offset(n.dx.clamp(0.0, 1.0), n.dy.clamp(0.0, 1.0));
            s.edit({
              'fx': {
                '${what}_xy': [_dragging!.dx, _dragging!.dy],
              },
            }, label: '$what place');
          }),
          onPanEnd: (_) {
            final at = _dragging!;
            final near = spots.keys.map((k) => (k, (spotAt(k, box) - at).distance)).reduce((a, b) => a.$2 < b.$2 ? a : b);
            if (near.$2 < 0.08) {
              s.edit({
                'fx': {'${what}_at': near.$1, '${what}_xy': null},
              }, label: '$what place');
            }
            s.settle();
            setState(() => _dragging = null);
          },
          child: Tooltip(
            message: what == 'clock' ? 'Drag the clock' : 'Drag the moon',
            child: Container(
              width: 28,
              height: 28,
              decoration: BoxDecoration(
                color: Tone.lamp,
                shape: BoxShape.circle,
                border: Border.all(color: Tone.dusk, width: 2),
              ),
              child: Icon(what == 'clock' ? Icons.schedule : Icons.dark_mode, size: 15, color: Tone.dusk),
            ),
          ),
        ),
      ),
    );
  }

  String _moving = '';

  /// The handle follows the divider the engine draws, wherever it was set.
  Widget _divider(Size box) {
    final down = s.compare['down'] == true;
    final at = num_(s.compare['at'], 0.5);
    final handle = MouseRegion(
      cursor: down ? SystemMouseCursors.resizeUpDown : SystemMouseCursors.resizeLeftRight,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanUpdate: (d) {
          _split = (at + (down ? d.delta.dy / box.height : d.delta.dx / box.width)).clamp(0.02, 0.98);
          s.setCompare({...s.compare, 'at': _split});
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

  Widget _badges(Status st, Model m) {
    final moved = m.takes.any((t) => t.enabled) || m.keys.isNotEmpty;
    return Stack(
      children: [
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
                  FilledButton(style: _small, onPressed: () => s.run('key_here'), child: Text(keyHere(s) ? 'Update keyframe' : 'Add keyframe')),
                  IconButton.filledTonal(
                    tooltip: 'Undo',
                    style: IconButton.styleFrom(backgroundColor: Tone.ridge, foregroundColor: Tone.snow, minimumSize: const Size(32, 32), visualDensity: VisualDensity.compact),
                    onPressed: m.raw['undo'] == true ? () => s.run('undo') : null,
                    icon: const Icon(Icons.undo, size: 18),
                  ),
                  FilledButton.tonal(
                    style: _small.merge(FilledButton.styleFrom(backgroundColor: Tone.ridge, foregroundColor: Tone.snow)),
                    onPressed: s.stopLooking,
                    child: const Text('Back to the move'),
                  ),
                ],
              ),
            ),
          ),
        if (s.compare['mode'] case final mode when mode != 'off')
          Positioned(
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
                        child: Text(
                          overflow: TextOverflow.ellipsis,
                          'Comparing: ${switch (mode) {
                            'split' => 'two photos',
                            'difference' => 'difference',
                            _ => 'before and after',
                          }}',
                          style: const TextStyle(fontSize: 12.5),
                        ),
                      ),
                      IconButton(
                        tooltip: 'Stop comparing',
                        visualDensity: VisualDensity.compact,
                        onPressed: () => s.setCompare(const {'mode': 'off'}),
                        icon: Icon(Icons.close, size: 16, color: Tone.lamp),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        if (s.compare['mode'] == 'before' && changes(m).isEmpty)
          Positioned(
            left: 0,
            right: 0,
            bottom: 14,
            child: Center(
              child: DecoratedBox(
                decoration: BoxDecoration(color: Tone.dusk.withValues(alpha: 0.85), borderRadius: BorderRadius.circular(6)),
                child: const Padding(
                  padding: EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                  child: Text('Nothing changed yet', style: TextStyle(fontSize: 13)),
                ),
              ),
            ),
          ),
      ],
    );
  }
}
