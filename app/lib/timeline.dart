/// The lanes: photos, camera, speed and light, all along the same night.
library;

import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'engine.dart';
import 'session.dart';
import 'style.dart';
import 'timing_editor.dart';

final _names = 76.0;
final _ruler = 22.0;
final _photos = 54.0;
final _camera = 46.0;
final _speed = 50.0;
final _light = 54.0;

/// Speeds shown in the lane, as powers of two.
final _low = -3.0, _high = 3.0;

enum _Grab { none, seek, from, to, point, pan, compare, trimFrom, trimTo, slide }

class TimelineView extends StatefulWidget {
  const TimelineView(this.session, {super.key, this.camera = true, this.speed = true, this.light = true});
  final Session session;

  /// Which lanes to show under the photos. A phone shows only the one being worked on.
  final bool camera, speed, light;
  @override
  State<TimelineView> createState() => TimelineViewState();
}

class TimelineViewState extends State<TimelineView> {
  /// Photos in view. Both ends may be fractions.
  final range = ValueNotifier<(double, double)>((0, 1));
  int _count = 0;
  double _width = 1;
  _Grab _grab = _Grab.none;
  int _point = -1;

  /// While changing a take: the take, and the photo the pointer went down on.
  Take? _take;
  double _grabbedAt = 0;

  /// The fewest photos across when zoomed in all the way.
  static final closest = 2.0;

  Session get s => widget.session;

  double get camera => widget.camera ? _camera : 0;
  double get speed => widget.speed ? _speed : 0;
  double get light => widget.light ? _light : 0;
  double get _speedY => _ruler + _photos + camera;

  /// Fingers cover more than a pointer does.
  double get _reach => onPhone ? 2.2 : 1;

  /// Where the fingers are. Two of them zoom and slide the night.
  final _fingers = <int, Offset>{};

  double get _span => range.value.$2 - range.value.$1;
  double xOf(double f) => (f - range.value.$1) / _span * _width;
  double photoAt(double x) => range.value.$1 + x / _width * _span;

  void _fit() => range.value = (-0.5, _count - 0.5);

  void zoom(double factor, [double? x]) {
    final at = x ?? xOf(s.status.value.photo).clamp(0, _width);
    final f = photoAt(at);
    final span = (_span * factor).clamp(math.min(closest, _count + 0.0), _count + 0.0);
    var a = f - at / _width * span;
    a = a.clamp(-0.5, _count - 0.5 - span);
    range.value = (a, a + span);
  }

  void pan(double photos) {
    final a = (range.value.$1 + photos).clamp(-0.5, _count - 0.5 - _span);
    range.value = (a, a + _span);
  }

  /// The photo compared with, when comparing with another photo.
  int? get compareWith => switch (s.compare['mode']) {
    'split' || 'difference' => s.compare['with'] as int?,
    _ => null,
  };

  List<Json> get _points => List<Json>.from(s.model!.speed['points'] as List);

  static double speedTop(double h, double v) => h * (1 - ((math.log(v) / math.ln2).clamp(_low, _high) - _low) / (_high - _low));
  static double speedOf(double h, double y) => math.pow(2, _low + (1 - (y / h).clamp(0.0, 1.0)) * (_high - _low)).toDouble();

  bool get _speedOn => s.model?.speed['enabled'] == true;

  int _pointAt(Offset p) {
    if (!_speedOn || !widget.speed || p.dy < _speedY || p.dy > _speedY + _speed) return -1;
    final pts = _points;
    for (var i = 0; i < pts.length; i++) {
      final o = Offset(xOf(num_(pts[i]['f'])), _speedY + speedTop(_speed, num_(pts[i]['speed'], 1)));
      if ((o - p).distance < 12 * _reach) return i;
    }
    return -1;
  }

  void _down(PointerDownEvent e) {
    final m = s.model;
    if (m == null) return;
    final p = e.localPosition;
    _fingers[e.pointer] = p;
    if (_fingers.length > 1) {
      _up(e);
      _fingers[e.pointer] = p;
      return;
    }
    if (e.buttons == kMiddleMouseButton) {
      _grab = _Grab.pan;
      return;
    }
    final i = _pointAt(p);
    if (e.buttons == kSecondaryMouseButton) {
      if (i >= 0) {
        s.edit({
          'speed': {'points': _points..removeAt(i)},
        });
      }
      return;
    }
    if (i >= 0) {
      _grab = _Grab.point;
      _point = i;
      return;
    }
    if (compareWith case final w? when p.dy < _ruler && (p.dx - xOf(w.toDouble())).abs() < 10 * _reach) {
      _grab = _Grab.compare;
      return;
    }
    if (p.dy > _ruler + _photos && p.dy < _speedY && !s.status.value.recording) {
      final t = m.takes.where((t) => t.id == s.selectedTake).firstOrNull;
      if (t != null) {
        final (a, b) = (xOf(t.from), xOf(t.to));
        final y = p.dy - _ruler - _photos;
        final grab = (p.dx - a).abs() < 7 * _reach
            ? _Grab.trimFrom
            : (p.dx - b).abs() < 7 * _reach
            ? _Grab.trimTo
            : p.dx > a && p.dx < b && y < 20
            ? _Grab.slide
            : null;
        if (grab != null) {
          _grab = grab;
          _take = t;
          _grabbedAt = photoAt(p.dx);
          return;
        }
      }
    }
    if (p.dy < _ruler + _photos) {
      final (a, b) = (xOf(m.from - 0.5), xOf(m.to - 0.5));
      if ((p.dx - a).abs() < 8 * _reach || (p.dx - b).abs() < 8 * _reach) {
        _grab = (p.dx - a).abs() < (p.dx - b).abs() ? _Grab.from : _Grab.to;
        return;
      }
    }
    if (p.dy > _ruler + _photos && p.dy < _speedY) {
      final f = photoAt(p.dx);
      final hit = m.takes.where((t) => t.from <= f && f <= t.to).lastOrNull;
      if (hit != null && hit.id != s.selectedTake) {
        setState(() => s.selectedTake = hit.id);
        s.poke();
      }
    }
    _grab = _Grab.seek;
    s.seekPhoto(photoAt(p.dx));
  }

  void _move(PointerMoveEvent e) {
    final m = s.model;
    if (m == null) return;
    if (_fingers.length > 1) {
      _pinch(e);
      return;
    }
    final x = e.localPosition.dx;
    final f = photoAt(x);
    switch (_grab) {
      case _Grab.none:
        break;
      case _Grab.seek:
        s.seekPhoto(f.clamp(0, _count - 1));
      case _Grab.pan:
        pan(-e.delta.dx / _width * _span);
      case _Grab.compare:
        s.setCompare({...s.compare, 'with': f.round().clamp(0, _count - 1)});
      case _Grab.trimFrom || _Grab.trimTo || _Grab.slide:
        _changeTake(f);
      case _Grab.from:
        final v = (f + 0.5).round().clamp(0, m.to - 1);
        if (v != m.from) _section(v, m.to);
      case _Grab.to:
        final v = (f + 0.5).round().clamp(m.from + 1, _count);
        if (v != m.to) _section(m.from, v);
      case _Grab.point:
        final pts = _points;
        if (_point >= pts.length) return;
        final lo = _point > 0 ? num_(pts[_point - 1]['f']) + 0.5 : 0.0;
        final hi = _point + 1 < pts.length ? num_(pts[_point + 1]['f']) - 0.5 : _count - 1.0;
        var v = speedOf(_speed, e.localPosition.dy - _speedY);
        if ((v - 1).abs() < 0.08) v = 1;
        pts[_point] = {'f': f.clamp(lo, math.max(lo, hi)), 'speed': v};
        s.edit({
          'speed': {'points': pts},
        }, label: 'speed point');
    }
  }

  void _pinch(PointerMoveEvent e) {
    final other = _fingers.entries.where((f) => f.key != e.pointer).first.value;
    final was = _fingers[e.pointer]!;
    final now = _fingers[e.pointer] = e.localPosition;
    final (before, after) = ((was.dx - other.dx).abs(), (now.dx - other.dx).abs());
    // Fingers nearly above each other say nothing about zooming.
    if (before > 24 && after > 24) zoom(before / after, other.dx);
    if (before <= 24 || after <= 24) pan((was.dx - now.dx) / 2 / _width * _span);
  }

  /// Trims or slides the grabbed take. The recording itself never changes.
  void _changeTake(double f) {
    final t = _take!;
    final (trim, shift) = (t.trim, t.shift);
    final (rawFrom, rawTo) = (t.from - trim[0] - shift, t.to + trim[1] - shift);
    Json adjust;
    switch (_grab) {
      case _Grab.trimFrom:
        adjust = {
          'trim': [(f - shift - rawFrom).clamp(0.0, rawTo - rawFrom - trim[1] - 2), trim[1]],
        };
      case _Grab.trimTo:
        adjust = {
          'trim': [trim[0], (rawTo + shift - f).clamp(0.0, rawTo - rawFrom - trim[0] - 2)],
        };
      default:
        final by = f - _grabbedAt;
        adjust = {'shift': (shift + by).clamp(-rawFrom - trim[0], _count - 1 - rawTo + trim[1])};
    }
    s.run('take', {'id': t.id, 'adjust': adjust});
    _take = s.model?.takes.where((x) => x.id == t.id).firstOrNull ?? t;
    _grabbedAt = f;
  }

  void _section(int a, int b) => s.edit({
    'section': [a, b],
  }, label: 'section');

  void _up(PointerEvent e) {
    if (_grab case _Grab.point || _Grab.from || _Grab.to || _Grab.trimFrom || _Grab.trimTo || _Grab.slide) s.settle();
    _take = null;
    _grab = _Grab.none;
    _fingers.remove(e.pointer);
  }

  /// Holding a point removes it, as a right-click does.
  void _hold(LongPressStartDetails d) {
    final i = _pointAt(d.localPosition);
    if (i < 0) return;
    _grab = _Grab.none;
    HapticFeedback.mediumImpact();
    s.edit({
      'speed': {'points': _points..removeAt(i)},
    });
  }

  void _doubleTap(TapDownDetails d) {
    final p = d.localPosition;
    if (!_speedOn || p.dy < _speedY || p.dy > _speedY + _speed) return;
    if (_pointAt(p) >= 0) return;
    final pts = _points
      ..add({'f': photoAt(p.dx).clamp(0, _count - 1), 'speed': speedOf(_speed, p.dy - _speedY)})
      ..sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
    s.edit({
      'speed': {'points': pts},
    });
  }

  void _signal(PointerSignalEvent e) {
    if (e is! PointerScrollEvent) return;
    GestureBinding.instance.pointerSignalResolver.register(e, (e) {
      e as PointerScrollEvent;
      final shift = HardwareKeyboard.instance.isShiftPressed;
      if (e.scrollDelta.dx != 0 || shift) {
        final d = e.scrollDelta.dx != 0 ? e.scrollDelta.dx : e.scrollDelta.dy;
        pan(d / _width * _span);
      } else {
        zoom(math.pow(1.0018, e.scrollDelta.dy).toDouble(), e.localPosition.dx);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: s,
      builder: (context, _) {
        final m = s.model;
        if (m != null && m.count != _count) {
          _count = m.count;
          _fit();
        }
        // On its own the strip of photos needs no name, and gets the whole width.
        final bare = onPhone && !widget.camera && !widget.speed && !widget.light;
        return SizedBox(
          height: _ruler + _photos + camera + speed + light + 4,
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (!bare) SizedBox(width: _names, child: _labels(m)),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, c) {
                    _width = math.max(1, c.maxWidth);
                    return Listener(
                      onPointerDown: _down,
                      onPointerMove: _move,
                      onPointerUp: _up,
                      onPointerCancel: _up,
                      onPointerSignal: _signal,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTapDown: _doubleTap,
                        onDoubleTap: () {},
                        onLongPressStart: onPhone ? _hold : null,
                        child: ClipRect(
                          child: Stack(
                            fit: StackFit.expand,
                            children: [
                              RepaintBoundary(child: CustomPaint(painter: _Lanes(this, Listenable.merge([s, range])))),
                              CustomPaint(painter: _Head(this, Listenable.merge([s, s.status, range]))),
                            ],
                          ),
                        ),
                      ),
                    );
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _labels(Model? m) {
    Widget name(String t, double h, Color c, [VoidCallback? open]) {
      final row = SizedBox(
        height: h,
        child: Row(
          children: [
            const SizedBox(width: 12),
            Container(width: 3, height: 14, color: c),
            const SizedBox(width: 7),
            Flexible(
              child: Text(t, style: const TextStyle(fontSize: 12), overflow: TextOverflow.ellipsis),
            ),
            if (open != null) ...[const SizedBox(width: 3), Icon(Icons.edit_outlined, size: 12, color: Tone.fog)],
          ],
        ),
      );
      return open == null
          ? row
          : Tooltip(
              message: 'Exact values',
              child: InkWell(onTap: open, child: row),
            );
    }

    return Column(
      children: [
        SizedBox(
          height: _ruler,
          child: ValueListenableBuilder(
            valueListenable: range,
            builder: (context, r, _) {
              final span = r.$2 - r.$1;
              final all = span >= _count - 0.01;
              return Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  _mini(Icons.remove, 'Zoom out', all ? null : () => zoom(1.6)),
                  _mini(Icons.fit_screen_outlined, 'Show all', all ? null : _fit),
                  _mini(Icons.add, 'Zoom in', span <= math.min(closest, _count.toDouble()) + 0.01 ? null : () => zoom(0.6)),
                ],
              );
            },
          ),
        ),
        name('Photos', _photos, Tone.fog),
        if (widget.camera) name('Framing', _camera, Tone.twilight, () => showDialog<void>(context: context, builder: (_) => KeysEditor(s))),
        if (widget.speed) name('Timing', _speed, Tone.lamp, () => showDialog<void>(context: context, builder: (_) => TimingEditor(s))),
        if (widget.light) name('Light', _light, Tone.aurora),
      ],
    );
  }

  /// A small button that greys out when it can do nothing.
  Widget _mini(IconData i, String tip, VoidCallback? f) => Semantics(
    button: true,
    enabled: f != null,
    label: tip,
    excludeSemantics: true,
    child: InkWell(
      onTap: f,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Icon(i, size: 14, color: f == null ? Tone.ridge : Tone.fog),
      ),
    ),
  );
}

class _Head extends CustomPainter {
  _Head(this.v, Listenable r) : super(repaint: r);
  final TimelineViewState v;

  @override
  void paint(Canvas canvas, Size size) {
    if (v.s.model == null) return;
    final st = v.s.status.value;
    final x = v.xOf(st.photo);
    final c = st.recording ? Tone.brake : Tone.lamp;
    // The move being recorded grows in the Camera lane, with where it points.
    if (v.s.recFrom case final from? when st.recording && v.camera > 0) {
      final top = _ruler + _photos + 4, h = _camera - 8;
      final r = Rect.fromLTRB(v.xOf(from), top, math.max(x, v.xOf(from) + 2), top + h);
      canvas.drawRRect(RRect.fromRectAndRadius(r, const Radius.circular(4)), Paint()..color = Tone.brake.withValues(alpha: 0.22));
      final path = Path();
      final pts = v.s.recPath;
      for (var i = 0; i < pts.length; i++) {
        final d = (pts[i].$2 - pts.first.$2 + 180) % 360 - 180;
        final y = top + h / 2 - (d / 90).clamp(-1.0, 1.0) * (h / 2 - 3);
        i == 0 ? path.moveTo(v.xOf(pts[i].$1), y) : path.lineTo(v.xOf(pts[i].$1), y);
      }
      canvas.drawPath(
        path,
        Paint()
          ..color = Tone.brake
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.8,
      );
    }
    // The photo compared with: a B flag on the ruler, dragged to choose another.
    if (v.compareWith case final w?) {
      final bx = v.xOf(w.toDouble());
      canvas.drawLine(Offset(bx, 14), Offset(bx, size.height), Paint()..color = Tone.snow.withValues(alpha: 0.5));
      final flag = RRect.fromRectAndRadius(Rect.fromCenter(center: Offset(bx, 8), width: 15, height: 14), const Radius.circular(3));
      canvas.drawRRect(flag, Paint()..color = Tone.snow);
      (TextPainter(
        text: TextSpan(
          text: 'B',
          style: TextStyle(color: Tone.dusk, fontSize: 10.5, fontWeight: FontWeight.w700),
        ),
        textDirection: TextDirection.ltr,
      )..layout()).paint(canvas, Offset(bx - 3.6, 1.5));
    }
    final p = Paint()
      ..color = c
      ..strokeWidth = 1.5;
    canvas.drawLine(Offset(x, 4), Offset(x, size.height), p);
    canvas.drawPath(
      Path()
        ..moveTo(x - 6, 0)
        ..lineTo(x + 6, 0)
        ..lineTo(x, 9)
        ..close(),
      p,
    );
  }

  @override
  bool shouldRepaint(_Head o) => false;
}

class _Lanes extends CustomPainter {
  _Lanes(this.v, Listenable r) : super(repaint: r);
  final TimelineViewState v;

  static final _text = <String, TextPainter>{};
  void _write(Canvas c, String s, Offset at, {Color? color, double size = 10.5}) {
    color ??= Tone.fog;
    final t = _text.putIfAbsent('$s|${color.toARGB32()}|$size', () {
      if (_text.length > 400) _text.clear();
      return TextPainter(
        text: TextSpan(
          text: s,
          style: TextStyle(color: color, fontSize: size, fontFeatures: digits.fontFeatures),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
    });
    t.paint(c, at);
  }

  @override
  void paint(Canvas canvas, Size size) {
    final s = v.s;
    final m = s.model;
    final f = s.frames;
    if (m == null) return;
    final w = size.width;
    final (a, b) = v.range.value;
    final first = a.floor().clamp(0, m.count - 1);
    final last = b.ceil().clamp(0, m.count - 1);
    final line = Paint()
      ..color = Tone.ridge
      ..strokeWidth = 1;

    var y = _ruler;
    for (final h in [_photos, v.camera, v.speed, v.light]) {
      canvas.drawLine(Offset(0, y), Offset(w, y), line);
      y += h;
    }
    if (f == null) return;

    _times(canvas, w, f, first, last);
    _strip(canvas, w, m, f, first, last);
    canvas.save();
    canvas.translate(0, _ruler + _photos);
    if (v.camera > 0) _moves(canvas, w, m);
    canvas.translate(0, v.camera);
    if (v.speed > 0) _speeds(canvas, w, m);
    canvas.translate(0, v.speed);
    if (v.light > 0) _lights(canvas, w, f, first, last);
    canvas.restore();

    // Outside the chosen section.
    final out = Paint()..color = Tone.dusk.withValues(alpha: 0.72);
    final (x0, x1) = (v.xOf(m.from - 0.5), v.xOf(m.to - 0.5));
    if (x0 > 0) canvas.drawRect(Rect.fromLTRB(0, _ruler, x0, size.height), out);
    if (x1 < w) canvas.drawRect(Rect.fromLTRB(x1, _ruler, w, size.height), out);
    final grip = Paint()..color = Tone.snow;
    for (final (x, side) in [(x0, 1.0), (x1, -1.0)]) {
      canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(side > 0 ? x : x - 5, _ruler + 1, 5, _photos - 2), const Radius.circular(2)), grip);
    }
  }

  void _times(Canvas canvas, double w, Frames f, int first, int last) {
    if (f.time.isEmpty) return;
    String hm(int ms) {
      final t = DateTime.fromMillisecondsSinceEpoch(ms, isUtc: true);
      return '${'${t.hour}'.padLeft(2, '0')}:${'${t.minute}'.padLeft(2, '0')}';
    }

    var next = -1e9;
    final step = math.max(1, (70 / w * (last - first + 1)).ceil());
    for (var i = first; i <= last && i < f.time.length; i += step) {
      final x = v.xOf(i.toDouble());
      if (x < next || x < 2) continue;
      _write(canvas, hm(f.time[i]), Offset(x, 5));
      next = x + 62;
    }
  }

  void _strip(Canvas canvas, double w, Model m, Frames f, int first, int last) {
    final top = _ruler + 2, h = _photos - 12;
    final tw = h * 1.5;
    final per = v._span / w * tw;
    // Steps of powers of two, so pictures stay put while zooming.
    var step = 1;
    while (step < per) {
      step *= 2;
    }
    final p = Paint()..filterQuality = FilterQuality.low;
    for (var i = first - first % step; i <= last; i += step) {
      if (i >= m.ready) break;
      final x = v.xOf(i - 0.5);
      final x2 = v.xOf(i + step - 0.5);
      final r = Rect.fromLTRB(x, top, math.max(x2 - 1, x + 1), top + h);
      final img = v.s.thumbs[m.thumb(i)];
      if (img == null) {
        canvas.drawRect(r, Paint()..color = Tone.slate);
        continue;
      }
      // The middle of the picture, as wide as the space.
      final sw = math.min(img.width.toDouble(), img.height * r.width / h);
      canvas.drawImageRect(img, Rect.fromCenter(center: Offset(img.width / 2, img.height / 2), width: sw, height: img.height.toDouble()), r, p);
    }
    // Excluded and doubtful photos, one mark each.
    final one = math.max(2.0, w / v._span);
    final gone = Paint()..color = Tone.brake;
    final veil = Paint()..color = Tone.brake.withValues(alpha: 0.35);
    final ask = Paint()..color = Tone.lamp;
    final review = m.review.toSet();
    for (var i = first; i <= last && i < f.used.length; i++) {
      if (f.used[i] && !review.contains(i)) continue;
      final x = v.xOf(i - 0.5);
      final mark = Rect.fromLTWH(x, top + h + 2, one, 5);
      if (!f.used[i]) {
        canvas.drawRect(Rect.fromLTWH(x, top, one, h), veil);
        canvas.drawRect(mark, gone);
      } else {
        canvas.drawRect(mark, ask);
      }
    }
  }

  void _moves(Canvas canvas, double w, Model m) {
    for (final t in m.takes) {
      final on = t.enabled;
      final r = RRect.fromLTRBR(v.xOf(t.from), 4, math.max(v.xOf(t.to), v.xOf(t.from) + 3), _camera - 4, const Radius.circular(4));
      final chosen = t.id == v.s.selectedTake;
      canvas.drawRRect(r, Paint()..color = Tone.twilight.withValues(alpha: on ? (chosen ? 0.38 : 0.22) : 0.07));
      if (chosen) {
        canvas.drawRRect(
          r,
          Paint()
            ..color = Tone.twilight
            ..style = PaintingStyle.stroke,
        );
      }
      canvas.save();
      canvas.clipRRect(r);
      _write(canvas, on ? t.name : '${t.name}, off', Offset(math.max(r.left, 0) + 6, 6), color: on ? Tone.snow : Tone.fog);
      canvas.restore();
      if (chosen) {
        // Ends trim, the name bar slides.
        final grip = Paint()..color = Tone.twilight;
        for (final gx in [r.left, r.right - 4]) {
          canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(gx, 8, 4, _camera - 16), const Radius.circular(2)), grip);
        }
      }
    }
    final c = v.s.curves;
    if (c == null) return;
    final moved = m.takes.any((t) => t.enabled) || m.keys.isNotEmpty;
    if (!moved) {
      _write(canvas, 'Still view. Press Record and drag the picture to film a move.', Offset(10, _camera / 2 - 7));
      return;
    }
    _curve(canvas, w, m, c.yaw, _camera, Tone.twilight);
    final dot = Paint()..color = Tone.snow;
    for (final k in m.keys) {
      final x = v.xOf(num_(k['f']));
      // Keyframes that stay until the next are square, gliding ones diamonds.
      if (k['ease'] == 'block' || k['ease'] == 'hold') {
        canvas.drawRect(Rect.fromCenter(center: Offset(x, _camera - 8), width: 9, height: 9), dot);
        continue;
      }
      canvas.drawPath(
        Path()
          ..moveTo(x, _camera - 13)
          ..lineTo(x + 5, _camera - 8)
          ..lineTo(x, _camera - 3)
          ..lineTo(x - 5, _camera - 8)
          ..close(),
        dot,
      );
    }
  }

  /// Draws evenly sampled values over the whole night, scaled to fit.
  void _curve(Canvas canvas, double w, Model m, Float32List d, double h, Color c) {
    var (lo, hi) = (double.infinity, -double.infinity);
    for (final x in d) {
      lo = math.min(lo, x);
      hi = math.max(hi, x);
    }
    if (hi - lo < 20) {
      final mid = (hi + lo) / 2;
      (lo, hi) = (mid - 10, mid + 10);
    }
    final path = Path();
    for (var i = 0; i < d.length; i++) {
      final x = v.xOf((m.count - 1) * i / (d.length - 1));
      final y = 6 + (h - 12) * (1 - (d[i] - lo) / (hi - lo));
      i == 0 ? path.moveTo(x, y) : path.lineTo(x, y);
    }
    canvas.drawPath(
      path,
      Paint()
        ..color = c
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.6,
    );
  }

  void _speeds(Canvas canvas, double w, Model m) {
    final on = m.speed['enabled'] == true;
    final used = on || m.takes.any((t) => t.enabled && t.useSpeed);
    final mid = TimelineViewState.speedTop(_speed, 1);
    canvas.drawLine(Offset(0, mid), Offset(w, mid), Paint()..color = Tone.ridge);
    // Speeds saved with a take but not in use.
    final saved = Paint()
      ..color = Tone.fog.withValues(alpha: 0.6)
      ..strokeWidth = 1.5;
    for (final t in m.takes.where((t) => t.enabled && !t.useSpeed && (t.speed - 1).abs() > 0.02)) {
      final y = TimelineViewState.speedTop(_speed, t.speed);
      for (var x = math.max(0.0, v.xOf(t.from)); x < math.min(w, v.xOf(t.to)); x += 9) {
        canvas.drawLine(Offset(x, y), Offset(x + 5, y), saved);
      }
      _write(canvas, '${times(t.speed)} recorded, off', Offset(math.max(6, v.xOf(t.from) + 6), y > 18 ? y - 15 : y + 3));
    }
    final c = v.s.curves;
    if (c == null || !used) return;
    final path = Path();
    for (var i = 0; i < c.speed.length; i++) {
      final x = v.xOf((m.count - 1) * i / (c.speed.length - 1));
      final y = TimelineViewState.speedTop(_speed, c.speed[i]);
      i == 0 ? path.moveTo(x, y) : path.lineTo(x, y);
    }
    canvas.drawPath(
      path,
      Paint()
        ..color = Tone.lamp
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.8,
    );
    if (!on) return;
    for (final p in m.speed['points'] as List) {
      final sp = num_(p['speed'], 1);
      final o = Offset(v.xOf(num_(p['f'])), TimelineViewState.speedTop(_speed, sp));
      // Points that hold their speed are square, gliding ones round.
      if (isBlock(Map<String, dynamic>.from(p as Map), m.speed['steps'] == true)) {
        canvas.drawRect(Rect.fromCenter(center: o, width: 9, height: 9), Paint()..color = Tone.snow);
      } else {
        canvas.drawCircle(o, 5, Paint()..color = Tone.snow);
      }
      _write(canvas, times(sp), o + Offset(8, o.dy > 16 ? -15 : 4), color: Tone.snow);
    }
  }

  void _lights(Canvas canvas, double w, Frames f, int first, int last) {
    final n = f.luma.length;
    if (n == 0) return;
    var top = 1.0;
    for (var i = 0; i < n; i++) {
      top = math.max(top, math.max(f.luma[i], f.sky[i]));
    }
    Path line(Float32List d, [Float32List? gain]) {
      final p = Path();
      final step = math.max(1, (v._span / w / 1.0).floor());
      var begun = false;
      for (var i = first; i <= last && i < n; i += step) {
        final y = 5 + (_light - 10) * (1 - (d[i] * (gain?[i] ?? 1) / top).clamp(0, 1));
        begun ? p.lineTo(v.xOf(i.toDouble()), y) : p.moveTo(v.xOf(i.toDouble()), y);
        begun = true;
      }
      return p;
    }

    Paint pen(Color c, double w) => Paint()
      ..color = c
      ..style = PaintingStyle.stroke
      ..strokeWidth = w;
    canvas.drawPath(line(f.ground), pen(Tone.fog.withValues(alpha: 0.45), 1));
    canvas.drawPath(line(f.sky, f.gain), pen(Tone.aurora, 1.6));
    canvas.drawPath(line(f.ground, f.gain), pen(Tone.snow.withValues(alpha: 0.8), 1.2));
  }

  @override
  bool shouldRepaint(_Lanes o) => true;
}

/// Kept here so tests can reach the drawing without a window.
@visibleForTesting
Future<ui.Image> paintLanes(TimelineViewState v, Size size) {
  final r = ui.PictureRecorder();
  _Lanes(v, v.range).paint(Canvas(r), size);
  return r.endRecording().toImage(size.width.toInt(), size.height.toInt());
}
