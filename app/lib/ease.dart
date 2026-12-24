/// How a keyframe or a timing point gets to the next one: names, and a little line that shows it.
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'style.dart';

/// For the Timing lane. Null follows the lane's default.
const eases = <String?, String>{null: 'Lane default', 'smooth': 'Smooth curve', ..._shared};

/// For keyframes of the framing.
const keyEases = <String?, String>{null: 'Smooth curve', 'through': 'Glide through', ..._shared};
const _shared = {'linear': 'Straight', 'in': 'Slow start', 'out': 'Slow end', 'block': 'Stay, then glide', 'hold': 'Stay, then jump'};

/// Extra turns that can be chosen on the way to the next keyframe, which has [now] already.
Map<int, String> turnsBeside(int now) => {if (now != 1) 1: 'Once around, right', if (now != -1) -1: 'Once around, left', if (now != 0) 0: 'No extra turn'};

/// The icon for turning so many times around.
IconData turnIcon(int turns) => turns == 0 ? Icons.block : (turns > 0 ? Icons.rotate_right : Icons.rotate_left);

/// How far along the value is, 0 to 1, for a share of the way.
double easeAt(String? ease, double x) => switch (ease) {
  'linear' => x,
  'in' => x * x * x,
  'out' => 1 - math.pow(1 - x, 3).toDouble(),
  'block' => x < 0.55 ? 0 : _smooth((x - 0.55) / 0.45),
  'hold' => x < 0.7 ? 0 : 1,
  // Does not come to rest at its ends.
  'through' => x + math.sin(x * 2 * math.pi) * 0.13,
  _ => _smooth(x),
};
double _smooth(double x) => x * x * (3 - 2 * x);

/// Draws the way to the next point inside [r]. The last point has none, and gets a flat line.
void paintEase(Canvas c, Rect r, String? ease, Color color, {bool last = false, double width = 1.5}) {
  final p = Path();
  for (var i = 0; i <= 20; i++) {
    final x = i / 20;
    final y = last ? 0.5 : easeAt(ease, x);
    final o = Offset(r.left + r.width * x, r.bottom - r.height * y);
    i == 0 ? p.moveTo(o.dx, o.dy) : p.lineTo(o.dx, o.dy);
  }
  c.drawPath(
    p,
    Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = width,
  );
}

/// The size of a keyframe or a point on the timeline.
const markSize = Size(17, 14);

/// A keyframe on the timeline, with its curve inside.
void paintMark(Canvas c, Offset at, String? ease, {bool last = false, bool lit = false}) {
  final r = Rect.fromCenter(center: at, width: markSize.width, height: markSize.height);
  final box = RRect.fromRectAndRadius(r, const Radius.circular(3.5));
  c.drawRRect(box, Paint()..color = lit ? Tone.lamp : Tone.snow);
  c.drawRRect(
    box,
    Paint()
      ..color = Tone.dusk
      ..style = PaintingStyle.stroke,
  );
  paintEase(c, r.deflate(3.4), ease, lit ? onLamp : (Tone.day ? Colors.white : Tone.dusk), last: last);
}

/// A mark where many are close together: only where it is.
void paintDot(Canvas c, Offset at) {
  c.drawCircle(at, 4.4, Paint()..color = Tone.slate);
  c.drawCircle(at, 3.2, Paint()..color = Tone.snow);
}

/// The same line for lists and menus.
class EaseIcon extends StatelessWidget {
  const EaseIcon(this.ease, {super.key, this.last = false, this.color});
  final String? ease;
  final bool last;
  final Color? color;

  @override
  Widget build(BuildContext context) => CustomPaint(size: const Size(20, 14), painter: _Line(ease, last, color ?? Tone.fog));
}

class _Line extends CustomPainter {
  _Line(this.ease, this.last, this.color);
  final String? ease;
  final bool last;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) => paintEase(canvas, (Offset.zero & size).deflate(1.5), ease, color, last: last, width: 1.7);

  @override
  bool shouldRepaint(_Line o) => o.ease != ease || o.last != last || o.color != color;
}
