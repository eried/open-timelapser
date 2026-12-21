/// The app icon, drawn in code so every size comes from one design.
library;

import 'dart:ui';

/// Night black behind the icon, also the splash colour.
const iconBackground = Color(0xFF0B0D11);
const _amber = Color(0xFFF3AE4B);

/// Draws the icon in a square of [size]. With [tile] it has its rounded dark tile;
/// without, only the lines, scaled by [art] around the centre (for Android's
/// adaptive icon, whose edges get cut away).
void paintAppIcon(Canvas c, double size, {bool tile = true, double art = 1}) {
  c.save();
  c.scale(size / 96);
  if (tile) {
    final r = RRect.fromRectAndRadius(const Rect.fromLTWH(0, 0, 96, 96), const Radius.circular(22));
    c.drawRRect(r, Paint()..shader = Gradient.linear(const Offset(0, 0), const Offset(0, 96), const [Color(0xFF05070A), Color(0xFF141922)]));
  }
  c.translate(48, 48);
  c.scale(art);
  c.translate(-48, -48);
  Paint pen(double w, [double a = 1]) => Paint()
    ..color = _amber.withValues(alpha: a)
    ..style = PaintingStyle.stroke
    ..strokeWidth = w
    ..strokeCap = StrokeCap.round
    ..strokeJoin = StrokeJoin.round;
  // A slideshow: the photo playing, its neighbours waiting on each side.
  const dim = Color(0xFF7A5A2A);
  final side = Paint()
    ..color = dim
    ..style = PaintingStyle.stroke
    ..strokeWidth = 2.5;
  for (final x in [10.0, 64.0]) {
    c.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(x, 32, 22, 32), const Radius.circular(3)), side);
  }
  final front = RRect.fromRectAndRadius(const Rect.fromLTWH(28, 24, 40, 48), const Radius.circular(4));
  c.drawRRect(front, Paint()..color = iconBackground);
  c.drawRRect(front, pen(3.5));
  c.drawPath(
    Path()
      ..moveTo(42, 38)
      ..lineTo(58, 48)
      ..lineTo(42, 58)
      ..close(),
    Paint()..color = _amber,
  );
  c.restore();
}
