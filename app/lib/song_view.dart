/// A few seconds of the song around the playhead, with the speed it makes. A phone shows it in
/// place of the lanes while the song is worked on, so what a setting does is seen as it is dragged.
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// How strong a hit has to be to count, as the bars are drawn.
double hitNeed(Model m) => 0.03 + 0.72 * math.pow(1 - num_((m.music['find'] as Json)['sense'], 0.5), 2);

/// Whether a beat of the song changes the speed.
bool beatCounts(Model m, int i) {
  final b = m.music['beat'] as Json;
  final every = (b['every'] as num).toInt(), first = (b['first'] as num).toInt();
  return b['mode'] != 'loud' && i >= first && (i - first) % every == 0;
}

/// The slowest and fastest speed a drawing has room for, as powers of two. Steps far apart, so it
/// does not shrink and grow along with a slider.
(double, double) speedRoom(Iterable<double> speeds) {
  var (lo, hi) = (-3.0, 3.0);
  for (final v in speeds) {
    if (v > 8.01) hi = 5.7;
    if (v < 0.124) lo = -4.4;
  }
  return (lo, hi);
}

class SongView extends StatefulWidget {
  const SongView(this.s, {super.key, required this.height});
  final Session s;
  final double height;
  @override
  State<SongView> createState() => SongViewState();
}

class SongViewState extends State<SongView> {
  Session get s => widget.s;

  /// The second it begins at, and how many it shows.
  double from = 0, span = 8;
  double _spanThen = 8;

  /// What the engine said last, for which part, and for which state of the project.
  List<double?> speed = const [], asked = const [];
  String? why;
  double begins = 0, ends = 0;
  Model? _of;

  double get _all => math.max(0.5, s.model?.duration ?? 0);

  @override
  void initState() {
    super.initState();
    from = s.status.value.t - span / 2;
    _keep();
    s.status.addListener(_follow);
  }

  @override
  void dispose() {
    s.status.removeListener(_follow);
    super.dispose();
  }

  void _keep() {
    span = span.clamp(math.min(2.0, _all), _all);
    from = from.clamp(0.0, math.max(0.0, _all - span));
  }

  /// While it plays, the playhead stays in the middle. Otherwise the view stays where it is as long
  /// as the playhead is in it, so before and after can be compared.
  void _follow() {
    if (!mounted) return;
    setState(() {
      final st = s.status.value;
      if (st.playing) {
        from = st.t - span / 2;
      } else if (st.t < from || st.t > from + span) {
        from = st.t - span / 2;
      }
      _keep();
    });
  }

  void _ask() {
    final m = s.model;
    if (m == null || identical(m, _of) && begins <= from && ends >= from + span) return;
    _of = m;
    // More than is seen, so it is not asked for with every picture that plays.
    // What is not applied yet takes long to work out, so for most videos only once.
    final whole = m.music['follow'] != true && _all <= 60;
    begins = whole ? 0 : math.max(0, from - span);
    ends = whole ? _all : math.min(_all, from + 2 * span);
    List<double?> line(dynamic l) => [for (final v in l as List? ?? const []) (v as num?)?.toDouble()];
    try {
      final r = s.engine.call('song_view', {'from': begins, 'to': ends, 'n': whole ? 4096 : 1500});
      if (r is! Map) return;
      speed = line(r['speed']);
      asked = line(r['asked']);
      why = r['why'] as String?;
    } on EngineError catch (e) {
      speed = asked = const [];
      why = e.message;
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: s,
    builder: (context, _) => LayoutBuilder(
      builder: (context, c) {
        final m = s.model;
        if (m == null) return const SizedBox();
        _keep();
        _ask();
        return Semantics(
          label: 'The song and the speed around the playhead. Drag to move through it.',
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapUp: (d) => s.run('seek', {'t': from + d.localPosition.dx / c.maxWidth * span}),
            onScaleStart: (_) => _spanThen = span,
            onScaleUpdate: (d) {
              if (d.pointerCount > 1) {
                setState(() {
                  final middle = from + span / 2;
                  span = _spanThen / d.scale;
                  _keep();
                  from = middle - span / 2;
                  _keep();
                });
                return;
              }
              // The song goes along with the finger, and the playhead stays in the middle.
              final to = (s.status.value.t - d.focalPointDelta.dx / c.maxWidth * span).clamp(0.0, _all);
              from = to - span / 2;
              s.run('seek', {'t': to});
            },
            child: SizedBox(
              height: widget.height,
              width: double.infinity,
              child: ClipRect(child: CustomPaint(painter: _SongViewPaint(this, m, s.status.value.t))),
            ),
          ),
        );
      },
    ),
  );
}

class _SongViewPaint extends CustomPainter {
  _SongViewPaint(this.v, this.m, this.t);
  final SongViewState v;
  final Model m;
  final double t;

  void _write(Canvas c, String s, Offset at, Color color, {bool left = false}) {
    final p = TextPainter(
      text: TextSpan(
        text: s,
        style: TextStyle(color: color, fontSize: 10.5, fontFeatures: digits.fontFeatures),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    p.paint(c, left ? at - Offset(p.width, 0) : at);
    p.dispose();
  }

  @override
  void paint(Canvas canvas, Size size) {
    final (w, h) = (size.width, size.height);
    canvas.drawRect(Offset.zero & size, Paint()..color = Tone.dusk);
    double x(double at) => (at - v.from) / v.span * w;
    final offset = num_(m.music['offset']);
    const songTop = 4.0;
    final songLow = h * 0.36, speedTop = songLow + 8, speedLow = h - 5;

    // The song: how strongly it hits, and the line over which hits count.
    final wave = m.music['wave'] as List? ?? const [], rise = m.music['rise'] as List? ?? const [];
    final need = hitNeed(m);
    double top(List<dynamic> l, double p) {
      final a = ((offset + v.from + p / w * v.span) * 20).floor(), b = ((offset + v.from + (p + 3) / w * v.span) * 20).ceil();
      var most = 0.0;
      for (var i = math.max(0, a); i < math.min(l.length, math.max(b, a + 1)); i++) {
        most = math.max(most, num_(l[i]));
      }
      return most;
    }

    final tall = songLow - songTop;
    final sound = Paint()..color = Tone.twilight.withValues(alpha: 0.35);
    for (var p = 0.0; p < w; p += 3) {
      final k = tall * math.sqrt(top(wave, p));
      canvas.drawRect(Rect.fromLTWH(p, songLow - k, 2, k), sound);
      final r = top(rise, p);
      if (r > 0.01) canvas.drawRect(Rect.fromLTWH(p, songLow - tall * r, 2, tall * r), Paint()..color = Tone.aurora.withValues(alpha: r >= need ? 0.9 : 0.35));
    }
    final own = num_((m.music['find'] as Json)['own']) > 0;
    if (!own) {
      final line = Paint()..color = Tone.fog.withValues(alpha: 0.7);
      for (var p = 0.0; p < w; p += 7) {
        canvas.drawLine(Offset(p, songLow - tall * need), Offset(p + 3, songLow - tall * need), line);
      }
    }
    // The beats go all the way down to what they do to the speed.
    for (final (i, b) in (m.music['beats'] as List).indexed) {
      final o = x(num_(b) - offset);
      if (o < -1 || o > w + 1) continue;
      final used = beatCounts(m, i);
      canvas.drawLine(Offset(o, 0), Offset(o, used ? h : 8), Paint()
        ..color = used ? Tone.snow.withValues(alpha: 0.45) : Tone.snow.withValues(alpha: 0.8)
        ..strokeWidth = 1);
    }

    final all = [...v.speed.nonNulls, ...v.asked.nonNulls];
    final (lo, hi) = speedRoom(all);
    double y(double speed) => speedLow - (speedLow - speedTop) * ((math.log(speed) / math.ln2).clamp(lo, hi) - lo) / (hi - lo);
    canvas.drawLine(Offset(0, y(1)), Offset(w, y(1)), Paint()..color = Tone.ridge);
    Path path(List<double?> l) {
      final p = Path();
      var begun = false;
      for (final (i, s) in l.indexed) {
        if (s == null) {
          begun = false;
          continue;
        }
        final at = Offset(x(v.begins + (v.ends - v.begins) * i / (l.length - 1)), y(s));
        begun ? p.lineTo(at.dx, at.dy) : p.moveTo(at.dx, at.dy);
        begun = true;
      }
      return p;
    }

    Paint pen(Color c, double w) => Paint()
      ..color = c
      ..style = PaintingStyle.stroke
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = w;
    final waits = v.asked.isNotEmpty;
    if (waits) canvas.drawPath(path(v.asked), pen(Tone.lamp, 1.8));
    if (v.speed.isNotEmpty) canvas.drawPath(path(v.speed), waits ? pen(Tone.fog.withValues(alpha: 0.8), 1.2) : pen(Tone.lamp, 1.8));

    // The fastest and slowest of what is in view, where they are.
    final shown = waits ? v.asked : v.speed;
    (double, double)? high, low;
    for (final (i, s) in shown.indexed) {
      final at = x(v.begins + (v.ends - v.begins) * i / (shown.length - 1));
      if (s == null || at < 0 || at > w) continue;
      if (high == null || s > high.$2 * 1.01) high = (at, s);
      if (low == null || s < low.$2 * 0.99) low = (at, s);
    }
    for (final p in {?high, if (high != null && low != null && high.$2 / low.$2 > 1.05) low}) {
      final right = p.$1 > w - 46;
      _write(canvas, times(p.$2), Offset(p.$1 + (right ? -5 : 5), (y(p.$2) - 6).clamp(speedTop - 4, h - 14)), Tone.snow, left: right);
    }
    if (v.why ?? (waits ? 'Not applied yet' : null) case final note?) _write(canvas, note, Offset(w - 6, 2), Tone.lamp, left: true);

    final now = x(t);
    canvas.drawLine(Offset(now, 0), Offset(now, h), Paint()
      ..color = Tone.lamp
      ..strokeWidth = 1.5);
  }

  @override
  bool shouldRepaint(_SongViewPaint o) => true;
}
