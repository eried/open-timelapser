/// The lanes: photos, camera, speed and light, all along the same night.
library;

import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'ease.dart';
import 'engine.dart';
import 'panels.dart' show PanelKind;
import 'session.dart';
import 'song_view.dart' show speedRoom;
import 'style.dart';
import 'timing_editor.dart';

/// Room for the lanes' names, or on a phone for their icons.
double get _names => onPhone ? 40 : 94;
final _ruler = 22.0;
final _photos = 54.0;
final _camera = 46.0;
final _speed = 50.0;
final _light = 54.0;


enum _Grab { none, seek, from, to, point, key, pan, compare, trimFrom, trimTo, slide }

class TimelineView extends StatefulWidget {
  const TimelineView(this.session, {super.key, this.camera = true, this.speed = true, this.light = true, this.steady = false});
  final Session session;

  /// How tall it is with the Timing lane alone.
  static double get speedHeight => _ruler + _photos + _speed + 4;

  /// Which lanes to show under the photos. A phone shows only the one being worked on.
  final bool camera, speed, light;

  /// How the photos are turned to keep them steady, which only a phone shows down here.
  final bool steady;
  @override
  State<TimelineView> createState() => TimelineViewState();
}

/// Directions without the leap where a turn passes straight behind: each goes on from the one before.
List<double> unturned(List<double> d) {
  final out = <double>[];
  var turn = 0.0;
  for (final x in d) {
    while (out.isNotEmpty && x + turn - out.last > 180) {
      turn -= 360;
    }
    while (out.isNotEmpty && x + turn - out.last < -180) {
      turn += 360;
    }
    out.add(x + turn);
  }
  return out;
}

class TimelineViewState extends State<TimelineView> {
  /// Photos in view. Both ends may be fractions.
  final range = ValueNotifier<(double, double)>((0, 1));
  int _count = 0;
  double _width = 1;
  _Grab _grab = _Grab.none;
  int _point = -1;

  /// Where the pointer went down, and whether what it holds has stayed there.
  Offset _pressed = Offset.zero;
  bool _still = false;

  /// The press was the second of two, which opened something. It is not also a tap.
  bool _opened = false;

  /// The project as it was then. Each step of a drag starts from it, because news of the step
  /// before may still be on its way.
  Model? _held;

  /// While changing a take: the take as it was then, and the photo the pointer went down on.
  Take? _take;
  double _grabbedAt = 0;

  /// What the drag asked for last, and how to put things back as they were.
  Object? _asked;
  VoidCallback? _back;

  /// The fewest photos across when zoomed in all the way.
  static final closest = 2.0;

  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    _was = s.status.value.photo;
    s.status.addListener(_follow);
  }

  @override
  void dispose() {
    s.status.removeListener(_follow);
    super.dispose();
  }

  /// Where the playhead was when last looked at, and whether it was running.
  double _was = 0;
  bool _ran = false;

  /// Zoomed in, the playhead stays in sight: page by page while it runs, otherwise by as little as
  /// it takes. Who slid the lanes elsewhere while it runs is left alone.
  void _follow() {
    final st = s.status.value;
    final (a, b) = range.value;
    bool seen(double f) => f >= a && f <= b;
    final (from, starts) = (_was, st.playing && !_ran);
    _was = st.photo;
    _ran = st.playing;
    if (_span >= _count - 0.01 || _fingers.isNotEmpty || seen(st.photo) || st.photo == from && !starts) return;
    if (st.playing) {
      if (seen(from) || starts) pan(st.photo - 0.05 * _span - a);
      return;
    }
    final more = math.max(0.5, 0.03 * _span);
    pan(st.photo > b ? st.photo + more - b : st.photo - more - a);
  }

  double get camera => widget.camera ? _camera : 0;
  double get speed => widget.speed ? _speed : 0;
  double get light => widget.light ? _light : 0;
  double get steady => widget.steady ? _light : 0;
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

  /// The speeds the lane has room for, as powers of two. They stay the same during a drag.
  (double, double) get room => speedRoom([for (final p in (_held ?? s.model)?.speed['points'] as List? ?? const []) num_((p as Map)['speed'], 1)]);

  static double speedTop(double h, double v, [(double, double) room = (-3, 3)]) => h * (1 - ((math.log(v) / math.ln2).clamp(room.$1, room.$2) - room.$1) / (room.$2 - room.$1));
  static double speedOf(double h, double y, [(double, double) room = (-3, 3)]) => math.pow(2, room.$1 + (1 - (y / h).clamp(0.0, 1.0)) * (room.$2 - room.$1)).toDouble();

  bool get _speedOn => s.model?.speed['enabled'] == true;

  int _pointAt(Offset p) {
    if (!_speedOn || !widget.speed || p.dy < _speedY || p.dy > _speedY + _speed) return -1;
    final pts = _points;
    for (var i = 0; i < pts.length; i++) {
      final o = Offset(xOf(num_(pts[i]['f'])), _speedY + speedTop(_speed, num_(pts[i]['speed'], 1), room));
      if ((o - p).distance < 12 * _reach) return i;
    }
    return -1;
  }

  List<Json> get _keys => [for (final k in s.model!.keys) Map<String, dynamic>.from(k)];

  /// Whether marks with their curve inside would cover each other, or nearly.
  bool crowded(List<dynamic> marks) {
    var before = double.negativeInfinity;
    for (final p in marks) {
      final x = xOf(num_((p as Map)['f']));
      if (x - before < markSize.width + 5) return true;
      before = x;
    }
    return false;
  }

  /// Where keyframes sit in their lane.
  static double keyTop(double h) => h - 12;

  int _keyAt(Offset p) {
    final m = s.model;
    if (m == null || !widget.camera) return -1;
    final y = _ruler + _photos + keyTop(camera);
    var (best, far) = (-1, 12.0 * _reach);
    for (final (i, k) in m.keys.indexed) {
      final d = (Offset(xOf(num_(k['f'])), y) - p).distance;
      if (d < far) (best, far) = (i, d);
    }
    return best;
  }

  void _saveKeys(List<Json> ks) => s.edit({'keys': ks}, label: 'keyframes');
  void _savePoints(List<Json> pts) => s.edit({
    'speed': {'points': pts},
  }, label: 'timing');

  void _editKeys([double? at]) => onPhone
      ? _pick('keyframe', at)
      : showDialog<void>(
          context: context,
          builder: (_) => KeysEditor(s, at: at),
        );
  void _editPoints([double? at]) => onPhone
      ? _pick('point', at)
      : showDialog<void>(
          context: context,
          builder: (_) => TimingEditor(s, at: at),
        );

  /// Goes to a point. A phone shows its settings in the panel, with the picture still in view.
  void _pick(String what, double? at) {
    if (at != null) s.seekPhoto(at);
    if (!onPhone) return;
    s.found.value = what;
    s.panelAsked.value = what == 'point' ? 'speed' : 'move';
  }

  /// What can be done with one keyframe or point, right where it is.
  Future<void> _options(Offset at, {required int key, required int point}) async {
    final isKey = key >= 0;
    final list = isKey ? _keys : _points;
    final i = isKey ? key : point;
    final f = num_(list[i]['f']);
    final ease = list[i]['ease'] as String?;
    PopupMenuItem<Object> item(Object value, Widget icon, String text, {bool on = false}) => PopupMenuItem(
      value: value,
      height: onPhone ? 44 : 36,
      child: Row(
        children: [
          SizedBox(width: 24, child: Center(child: icon)),
          const SizedBox(width: 10),
          Text(text, style: TextStyle(fontSize: 13, color: on ? Tone.lamp : null)),
        ],
      ),
    );
    final screen = Overlay.of(context).context.findRenderObject()! as RenderBox;
    final what = await showMenu<Object>(
      context: context,
      position: RelativeRect.fromRect(at & Size.zero, Offset.zero & screen.size),
      items: [
        item('go', const PlayheadIcon(), 'Go to photo ${f.round() + 1}'),
        item('edit', const Icon(Icons.edit_outlined, size: 16), 'Edit'),
        if (i < list.length - 1) ...[
          const PopupMenuDivider(),
          for (final e in (isKey ? keyEases : eases).entries) item((e.key,), EaseIcon(e.key, color: e.key == ease ? Tone.lamp : null), e.value, on: e.key == ease),
        ],
        const PopupMenuDivider(),
        item('remove', const Icon(Icons.close, size: 17), 'Remove'),
      ],
    );
    if (!mounted || what == null) return;
    switch (what) {
      case 'go':
        s.seekPhoto(f);
      case 'edit':
        s.seekPhoto(f);
        isKey ? _editKeys(f) : _editPoints(f);
      case 'remove':
        list.removeAt(i);
        isKey ? _saveKeys(list) : _savePoints(list);
        s.settle();
      case (final String? e,):
        e == null ? list[i].remove('ease') : list[i]['ease'] = e;
        isKey ? _saveKeys(list) : _savePoints(list);
        s.settle();
    }
  }

  void _down(PointerDownEvent e) {
    final m = s.newest;
    if (m == null) return;
    final p = e.localPosition;
    _fingers[e.pointer] = p;
    if (_fingers.length > 1) {
      // This is about zooming, so what the first finger began does not count.
      _drop();
      return;
    }
    _pressed = p;
    _still = true;
    _held = m;
    _asked = _back = null;
    if (e.buttons == kMiddleMouseButton) {
      _grab = _Grab.pan;
      return;
    }
    final i = _pointAt(p);
    final k = _keyAt(p);
    if (e.buttons == kSecondaryMouseButton) {
      if (i >= 0 || k >= 0) _options(e.position, key: k, point: i);
      return;
    }
    if (k >= 0 && !s.status.value.recording) {
      _grab = _Grab.key;
      _point = k;
      _asked = num_(m.keys[k]['f']);
      return;
    }
    if (i >= 0) {
      _grab = _Grab.point;
      _point = i;
      _asked = num_(_points[i]['f']);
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
    // Only where the handles are drawn: on the ruler above them it is the playhead that is pulled.
    if (p.dy >= _ruler && p.dy < _ruler + _photos) {
      final (a, b) = (xOf(m.from - 0.5), xOf(m.to - 0.5));
      if ((p.dx - a).abs() < 8 * _reach || (p.dx - b).abs() < 8 * _reach) {
        _grab = (p.dx - a).abs() < (p.dx - b).abs() ? _Grab.from : _Grab.to;
        _asked = (m.from, m.to);
        return;
      }
    }
    _grab = _Grab.seek;
    // A finger may be the first of two that zoom, so it counts once it moves or is lifted.
    if (!onPhone) _goTo(p);
  }

  /// The playhead goes to the place pressed, and a move that lies there is chosen.
  void _goTo(Offset p) {
    final f = photoAt(p.dx);
    if (p.dy > _ruler + _photos && p.dy < _speedY) {
      final hit = s.model?.takes.where((t) => t.from <= f && f <= t.to).lastOrNull;
      if (hit != null && hit.id != s.selectedTake) {
        setState(() => s.selectedTake = hit.id);
        s.poke();
      }
    }
    s.seekPhoto(f);
  }

  void _move(PointerMoveEvent e) {
    if (_fingers.length > 1) {
      _pinch(e);
      return;
    }
    final m = _held;
    if (m == null || s.model == null) return;
    _fingers[e.pointer] = e.localPosition;
    // A finger is never quite still, and a click is no drag. The playhead follows a mouse at once.
    if (_still) {
      final at = _grab == _Grab.seek && !onPhone || _grab == _Grab.pan ? 0 : (onPhone ? 8 : 3);
      if ((e.localPosition - _pressed).distance < at) return;
      _still = false;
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
        _section((f + 0.5).round().clamp(0, m.to - 1), m.to);
      case _Grab.to:
        _section(m.from, (f + 0.5).round().clamp(m.from + 1, _count));
      case _Grab.key:
        final ks = [for (final k in m.keys) Json.of(k)];
        // Whole photos, and never past a neighbour.
        final lo = _point > 0 ? num_(ks[_point - 1]['f']) + 1 : 0.0;
        final hi = _point + 1 < ks.length ? num_(ks[_point + 1]['f']) - 1 : _count - 1.0;
        final to = f.roundToDouble().clamp(lo, math.max(lo, hi));
        if (to == _asked) return;
        _asked = to;
        _back = () => _saveKeys(m.keys);
        ks[_point]['f'] = to;
        _saveKeys(ks);
      case _Grab.point:
        final was = List<Json>.from(m.speed['points'] as List);
        final pts = [...was];
        final lo = _point > 0 ? num_(pts[_point - 1]['f']) + 0.5 : 0.0;
        final hi = _point + 1 < pts.length ? num_(pts[_point + 1]['f']) - 0.5 : _count - 1.0;
        var v = speedOf(_speed, e.localPosition.dy - _speedY, room);
        if ((v - 1).abs() < 0.08) v = 1;
        final to = f.clamp(lo, math.max(lo, hi)).toDouble();
        _asked = to;
        pts[_point] = {...pts[_point], 'f': to, 'speed': v};
        void save(List<Json> l) => s.edit({
          'speed': {'points': l},
        }, label: 'speed point');
        _back = () => save(was);
        save(pts);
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
    void save(Json adjust) => s.tune(t.id, {'adjust': adjust});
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
    _back = () => save({'trim': trim, 'shift': shift});
    save(adjust);
  }

  void _section(int a, int b) {
    if (_asked == (a, b)) return;
    final m = _held!;
    void save(int a, int b) => s.edit({
      'section': [a, b],
    }, label: 'section');
    _asked = (a, b);
    _back = () => save(m.from, m.to);
    save(a, b);
  }

  void _up(PointerUpEvent e) {
    _fingers.remove(e.pointer);
    if (_still && !_opened && (_grab == _Grab.seek && onPhone || _grab == _Grab.from || _grab == _Grab.to)) _goTo(e.localPosition);
    _opened = false;
    // Pressed without moving it: go there. On a phone the playhead also goes along with a move,
    // so its settings are the ones in the panel.
    if ((_still || onPhone) && (_grab == _Grab.point || _grab == _Grab.key)) _pick(_grab == _Grab.key ? 'keyframe' : 'point', num_(_asked));
    _back = null;
    _drop();
  }

  /// The system took the finger for something of its own, such as Back.
  void _cancel(PointerCancelEvent e) {
    _fingers.remove(e.pointer);
    _drop();
  }

  /// Ends what the pointer held. What a drag had changed until then is put back, unless it was let go.
  void _drop() {
    _back?.call();
    if (_grab case _Grab.point || _Grab.key || _Grab.from || _Grab.to || _Grab.trimFrom || _Grab.trimTo || _Grab.slide) s.settle();
    _back = _take = _held = _asked = null;
    _grab = _Grab.none;
    _still = false;
  }

  /// Holding a keyframe or a point shows what a right-click does, unless it is being moved.
  void _hold(LongPressStartDetails d) {
    final (i, k) = (_pointAt(d.localPosition), _keyAt(d.localPosition));
    if (i < 0 && k < 0 || !_still) return;
    _grab = _Grab.none;
    HapticFeedback.mediumImpact();
    _options(d.globalPosition, key: k, point: i);
  }

  void _doubleTap(TapDownDetails d) {
    final p = d.localPosition;
    final f = photoAt(p.dx).clamp(0.0, _count - 1.0);
    if (p.dy < _ruler) return;
    _opened = true;
    // Each lane opens what was pressed.
    if (p.dy < _ruler + _photos) {
      s.showManager(true, show: 'all', photo: f.round());
      return;
    }
    if (p.dy < _speedY) {
      final k = _keyAt(p);
      if (k >= 0) return _editKeys(num_(_keys[k]['f']));
      final hit = s.model!.takes.where((t) => t.from <= f && f <= t.to).lastOrNull;
      s.selectedTake = hit?.id ?? s.selectedTake;
      s.panelAsked.value = 'move';
      s.refreshScreens();
      return;
    }
    if (p.dy > _speedY + speed) {
      s.panelAsked.value = 'light';
      return;
    }
    final at = _pointAt(p);
    if (at >= 0) return _editPoints(num_(_points[at]['f']));
    if (!_speedOn) return _editPoints();
    final pts = _points
      ..add({'f': photoAt(p.dx).clamp(0, _count - 1), 'speed': speedOf(_speed, p.dy - _speedY, room)})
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

  /// Two fingers on a trackpad: how far apart they were while they pinch, and whether they go
  /// along the night.
  double? _apart;
  bool? _along;
  void _touch(PointerPanZoomStartEvent _) => _apart = _along = null;

  /// Pinching zooms. Sideways slides the night, and up or down zooms like a wheel.
  void _swipe(PointerPanZoomUpdateEvent e) {
    if (_apart != null || (e.scale - 1).abs() > 0.01) {
      zoom((_apart ?? 1) / e.scale, e.localPosition.dx);
      _apart = e.scale;
      return;
    }
    if (_along == null && e.pan.distance < 4) return;
    _along ??= e.pan.dx.abs() >= e.pan.dy.abs();
    _along! ? pan(-e.panDelta.dx / _width * _span) : zoom(math.pow(1.0018, -e.panDelta.dy).toDouble(), e.localPosition.dx);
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
        return SizedBox(
          height: _ruler + _photos + camera + speed + light + steady + 4,
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SizedBox(width: _names, child: _labels(m)),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, c) {
                    _width = math.max(1, c.maxWidth);
                    return Listener(
                      onPointerDown: _down,
                      onPointerMove: _move,
                      onPointerUp: _up,
                      onPointerCancel: _cancel,
                      onPointerSignal: _signal,
                      onPointerPanZoomStart: _touch,
                      onPointerPanZoomUpdate: _swipe,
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
    // A lane's name opens the panel that belongs to it.
    Widget name(PanelKind k, double h, Color c) => Tooltip(
      message: 'Open ${k.label}',
      child: InkWell(
        onTap: () => s.panelAsked.value = k.name,
        child: SizedBox(
          height: h,
          child: onPhone
              ? Center(
                  child: Icon(k.icon, size: 18, color: c, semanticLabel: k.label),
                )
              : Row(
                  children: [
                    const SizedBox(width: 12),
                    Container(width: 3, height: 14, color: c),
                    const SizedBox(width: 7),
                    Flexible(
                      child: Text(k.label, style: const TextStyle(fontSize: 12), overflow: TextOverflow.ellipsis),
                    ),
                  ],
                ),
        ),
      ),
    );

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
                  // Two fingers do this on a phone.
                  if (!onPhone) _mini(Icons.remove, 'Zoom out', all ? null : () => zoom(1.6)),
                  _mini(Icons.fit_screen_outlined, 'Show all', all ? null : _fit),
                  if (!onPhone) _mini(Icons.add, 'Zoom in', span <= math.min(closest, _count.toDouble()) + 0.01 ? null : () => zoom(0.6)),
                ],
              );
            },
          ),
        ),
        name(PanelKind.photos, _photos, Tone.fog),
        if (widget.camera) name(PanelKind.move, _camera, Tone.twilight),
        if (widget.speed) name(PanelKind.speed, _speed, Tone.lamp),
        if (widget.light) name(PanelKind.light, _light, Tone.aurora),
        if (widget.steady) name(PanelKind.steady, _light, Tone.twilight),
      ],
    );
  }

  /// A small button that greys out when it can do nothing.
  Widget _mini(IconData i, String tip, VoidCallback? f) => Semantics(
    button: true,
    enabled: f != null,
    label: tip,
    child: InkWell(
      onTap: f,
      child: SizedBox(
        width: onPhone ? 36 : 22,
        height: _ruler,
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
    // The keyframe or point it stands on, in full also where they are crowded.
    final m = v.s.model!;
    if (v.camera > 0) {
      final i = atPlayhead(m.keys, st.photo);
      if (i >= 0) paintMark(canvas, Offset(v.xOf(num_(m.keys[i]['f'])), _ruler + _photos + TimelineViewState.keyTop(_camera)), m.keys[i]['ease'] as String?, last: i == m.keys.length - 1, lit: true);
    }
    if (v.speed > 0 && v._speedOn) {
      final all = v._points;
      final i = atPlayhead(all, st.photo);
      if (i >= 0) {
        final q = all[i];
        final o = Offset(v.xOf(num_(q['f'])), v._speedY + TimelineViewState.speedTop(_speed, num_(q['speed'], 1), v.room));
        paintMark(canvas, o, (q['ease'] as String?) ?? (m.speed['steps'] == true ? 'block' : null), last: i == all.length - 1, lit: true);
      }
    }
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
    for (final h in [_photos, v.camera, v.speed, v.light, v.steady]) {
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
    canvas.translate(0, v.light);
    if (v.steady > 0) _turns(canvas, w, f, first, last);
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
    // Height and zoom only where they change, or there would be two flat lines more.
    bool changes(List<double> d) => d.isNotEmpty && d.reduce(math.max) - d.reduce(math.min) > 1;
    final (up, zoom) = (changes(c.pitch), changes(c.fov));
    if (zoom) _curve(canvas, w, m, [for (final v in c.fov) -v], _camera, Tone.snow.withValues(alpha: 0.6), thick: 1.1);
    if (up) _curve(canvas, w, m, c.pitch, _camera, Tone.aurora.withValues(alpha: 0.8), thick: 1.1);
    _curve(canvas, w, m, unturned(c.yaw), _camera, Tone.twilight);
    if (up || zoom) _key(canvas, w, [('Sideways', Tone.twilight), if (up) ('Up', Tone.aurora), if (zoom) ('Zoom', Tone.snow)]);
    for (final (i, k) in m.keys.indexed) {
      final o = Offset(v.xOf(num_(k['f'])), TimelineViewState.keyTop(_camera));
      v.crowded(m.keys) ? paintDot(canvas, o) : paintMark(canvas, o, k['ease'] as String?, last: i == m.keys.length - 1);
    }
  }

  /// Draws evenly sampled values over the whole night, scaled to fit.
  void _curve(Canvas canvas, double w, Model m, List<double> d, double h, Color c, {double thick = 1.6}) {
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
        ..strokeWidth = thick,
    );
  }

  void _speeds(Canvas canvas, double w, Model m) {
    final on = m.speed['enabled'] == true;
    final used = on || m.takes.any((t) => t.enabled && t.useSpeed);
    final room = v.room;
    final mid = TimelineViewState.speedTop(_speed, 1, room);
    canvas.drawLine(Offset(0, mid), Offset(w, mid), Paint()..color = Tone.ridge);
    // Speeds saved with a take but not in use.
    final saved = Paint()
      ..color = Tone.fog.withValues(alpha: 0.6)
      ..strokeWidth = 1.5;
    for (final t in m.takes.where((t) => t.enabled && !t.useSpeed && (t.speed - 1).abs() > 0.02)) {
      final y = TimelineViewState.speedTop(_speed, t.speed, room);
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
      final y = TimelineViewState.speedTop(_speed, c.speed[i], room);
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
    final all = m.speed['points'] as List;
    Offset place(dynamic p) => Offset(v.xOf(num_(p['f'])), TimelineViewState.speedTop(_speed, num_(p['speed'], 1), room));
    // Where many points are close together, only the speeds that can be read are written.
    final crowded = v.crowded(all);
    final taken = [for (final p in all) Rect.fromCenter(center: place(p), width: crowded ? 9 : 20, height: crowded ? 9 : 17)];
    for (final (i, p) in all.indexed) {
      final sp = num_(p['speed'], 1);
      final o = place(p);
      crowded ? paintDot(canvas, o) : paintMark(canvas, o, (p['ease'] as String?) ?? (m.speed['steps'] == true ? 'block' : null), last: i == all.length - 1);
      final wide = times(sp).length * 6.5;
      // On the left of the mark where the right edge would cut it off.
      final at = o + Offset(o.dx + 11 + wide > w ? -11 - wide : 11, o.dy > 16 ? -15 : 4);
      final room = at & Size(wide, 13);
      if (taken.indexed.any((r) => r.$1 != i && r.$2.overlaps(room))) continue;
      taken.add(room);
      _write(canvas, times(sp), at, color: Tone.snow);
    }
  }

  /// What lines are, in their colours, at the right edge.
  void _key(Canvas canvas, double w, List<(String, Color)> all) {
    var x = w - 6;
    for (final (name, c) in all.reversed) {
      x -= name.length * 5.6;
      _write(canvas, name, Offset(x, 1), color: c, size: 9.5);
      x -= 8;
    }
  }

  /// How far each photo is turned to keep it steady, over how far the camera had moved.
  void _turns(Canvas canvas, double w, Frames f, int first, int last) {
    final all = [(f.yaw, f.fixYaw, 'Sideways', Tone.twilight), (f.pitch, f.fixPitch, 'Up', Tone.aurora), (f.roll, f.fixRoll, 'Rotation', Tone.lamp)];
    // Measured by the camera, so with less strength the lines get flatter rather than rescaled.
    var most = 0.5;
    for (final (moved, fix, _, _) in all) {
      for (final d in [moved, fix]) {
        for (final v in d) {
          most = math.max(most, v.abs());
        }
      }
    }
    final step = math.max(1, (v._span / w).floor());
    void line(Float32List d, Color c, double thick) {
      if (d.isEmpty) return;
      final p = Path();
      for (var i = first; i <= last && i < d.length; i += step) {
        final at = Offset(v.xOf(i.toDouble()), _light / 2 - d[i] / most * (_light / 2 - 4));
        i == first ? p.moveTo(at.dx, at.dy) : p.lineTo(at.dx, at.dy);
      }
      canvas.drawPath(p, Paint()
        ..color = c
        ..style = PaintingStyle.stroke
        ..strokeWidth = thick);
    }

    for (final (moved, _, _, c) in all) {
      line(moved, c.withValues(alpha: 0.3), 1);
    }
    for (final (_, fix, _, c) in all) {
      line(fix, c, 1.5);
    }
    _key(canvas, w, [for (final (_, _, name, c) in all) (name, c)]);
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
