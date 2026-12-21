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
  // A 360 strip, bent.
  c.drawPath(
    Path()
      ..moveTo(16, 34)
      ..arcToPoint(const Offset(80, 34), radius: const Radius.elliptical(32, 12))
      ..lineTo(80, 66)
      ..arcToPoint(const Offset(16, 66), radius: const Radius.elliptical(32, 12), clockwise: false)
      ..close(),
    pen(4),
  );
  // Mountains, a star arc and a star.
  c.drawPath(
    Path()
      ..moveTo(24, 60)
      ..relativeLineTo(10, -10)
      ..relativeLineTo(8, 6)
      ..relativeLineTo(10, -12)
      ..relativeLineTo(12, 12)
      ..relativeLineTo(8, -6)
      ..relativeLineTo(6, 6),
    pen(3),
  );
  c.drawPath(
    Path()
      ..moveTo(34, 44)
      ..arcToPoint(const Offset(56, 40), radius: const Radius.circular(14)),
    pen(2, 0.7),
  );
  c.drawCircle(const Offset(62, 40), 2, Paint()..color = _amber);
  c.restore();
}
