/// How the colours of the picture are spread, kept up to date while editing.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

class ColourHistogram extends StatefulWidget {
  const ColourHistogram(this.s, this.look, {super.key});
  final Session s;

  /// The colour settings: a change asks for the picture's colours again.
  final Json look;

  @override
  State<ColourHistogram> createState() => _ColourHistogramState();
}

class _ColourHistogramState extends State<ColourHistogram> {
  Json? _h;
  int _photo = -1;
  late Json _seen;
  bool _asking = false, _again = false;
  Timer? _soon;

  Session get s => widget.s;

  @override
  void initState() {
    super.initState();
    _seen = Map.of(widget.look);
    s.status.addListener(_moved);
    _ask();
  }

  @override
  void didUpdateWidget(ColourHistogram old) {
    super.didUpdateWidget(old);
    if (!_same(_seen, widget.look)) {
      _seen = Map.of(widget.look);
      _later(const Duration(milliseconds: 120));
    }
  }

  static bool _same(Json a, Json b) => a.length == b.length && a.keys.every((k) => a[k] == b[k]);

  @override
  void dispose() {
    s.status.removeListener(_moved);
    _soon?.cancel();
    super.dispose();
  }

  void _moved() {
    final st = s.status.value;
    final f = st.photo.round();
    if (f == _photo) return;
    _photo = f;
    // While playing, a few a second; when standing still, soon after the picture settles.
    if (st.playing && (_soon?.isActive ?? false)) return;
    _later(Duration(milliseconds: st.playing ? 400 : 150));
  }

  void _later(Duration d) {
    _soon?.cancel();
    _soon = Timer(d, _ask);
  }

  Future<void> _ask() async {
    if (_asking) {
      _again = true;
      return;
    }
    _asking = true;
    do {
      _again = false;
      try {
        final r = await s.engine.callSlow('colours');
        if (mounted && r is Map) setState(() => _h = r.cast<String, dynamic>());
      } on EngineError {
        break;
      }
    } while (_again && mounted);
    _asking = false;
  }

  @override
  Widget build(BuildContext context) {
    final h = _h;
    final dark = num_(h?['dark']).toDouble(), bright = num_(h?['bright']).toDouble();
    String pct(double v) => v < 0.001 ? 'none' : '${(v * 100).toStringAsFixed(v < 0.1 ? 1 : 0)}%';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          label: 'Histogram of the picture',
          child: ClipRRect(
            borderRadius: BorderRadius.circular(5),
            child: SizedBox(
              height: 84,
              child: CustomPaint(painter: _Bars(h, Tone.dusk, Tone.snow, Tone.ridge)),
            ),
          ),
        ),
        const SizedBox(height: 4),
        Row(
          children: [
            Expanded(child: Text('Pure black ${pct(dark)}', style: TextStyle(fontSize: 12, color: dark > 0.05 ? Tone.lamp : Tone.fog))),
            Text('Pure white ${pct(bright)}', style: TextStyle(fontSize: 12, color: bright > 0.01 ? Tone.lamp : Tone.fog)),
          ],
        ),
      ],
    );
  }
}

class _Bars extends CustomPainter {
  _Bars(this.h, this.back, this.line, this.grid);
  final Json? h;
  final Color back, line, grid;

  @override
  void paint(Canvas c, Size size) {
    c.drawRect(Offset.zero & size, Paint()..color = back);
    final g = Paint()
      ..color = grid
      ..strokeWidth = 1;
    for (final k in [0.25, 0.5, 0.75]) {
      c.drawLine(Offset(size.width * k, 0), Offset(size.width * k, size.height), g);
    }
    final h = this.h;
    if (h == null) return;
    Path shape(List v) {
      final p = Path()..moveTo(0, size.height);
      for (var i = 0; i < v.length; i++) {
        final x = (i + 0.5) / v.length * size.width;
        // A square root shows the low bars too, next to a tall black sky.
        final y = size.height * (1 - 0.94 * math.sqrt(num_(v[i]).toDouble().clamp(0.0, 1.0)));
        if (i == 0) p.lineTo(0, y);
        p.lineTo(x, y);
      }
      return p
        ..lineTo(size.width, size.height)
        ..close();
    }

    for (final (k, col) in [('r', const Color(0xFFE5484D)), ('g', const Color(0xFF46A758)), ('b', const Color(0xFF3E63DD))]) {
      if (h[k] case final List v) {
        c.drawPath(shape(v), Paint()
          ..color = col.withValues(alpha: 0.55)
          ..blendMode = BlendMode.plus);
      }
    }
    if (h['l'] case final List v) {
      final p = Path();
      for (var i = 0; i < v.length; i++) {
        final x = (i + 0.5) / v.length * size.width;
        final y = size.height * (1 - 0.94 * math.sqrt(num_(v[i]).toDouble().clamp(0.0, 1.0)));
        i == 0 ? p.moveTo(x, y) : p.lineTo(x, y);
      }
      c.drawPath(p, Paint()
        ..color = line.withValues(alpha: 0.85)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.4);
    }
  }

  @override
  bool shouldRepaint(_Bars o) => o.h != h || o.back != back;
}
