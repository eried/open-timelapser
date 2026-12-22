/// The app icon, drawn in code so every size comes from one design.
library;

import 'dart:io';
import 'dart:math' as math;
import 'dart:ui';

/// Behind the icon and on the splash.
const iconBackground = Color(0xFF000000);
const _amber = Color(0xFFF3AE4B);

/// Draws the icon in a square of [size]: stars turning around the pole over a ridge, on black
/// with some room around. With [tile] the black has round corners; without there is none.
/// [art] is how much of the square the drawing fills.
void paintAppIcon(Canvas c, double size, {bool tile = true, double art = 0.8}) {
  c.save();
  c.scale(size / 96);
  if (tile) c.drawRRect(RRect.fromRectAndRadius(const Rect.fromLTWH(0, 0, 96, 96), const Radius.circular(22)), Paint()..color = iconBackground);
  c.translate(48, 48);
  c.scale(art);
  // The drawing is a little higher than it is centred.
  c.translate(-48, -44.5);
  Paint pen(Color color, double w) => Paint()
    ..color = color
    ..style = PaintingStyle.stroke
    ..strokeWidth = w
    ..strokeCap = StrokeCap.round
    ..strokeJoin = StrokeJoin.round;
  const white = Color(0xFFFFFFFF), pole = Offset(48, 52);
  // Radius, where the trail begins and ends in degrees, colour and strength.
  for (final (r, from, to, color, a) in const [
    (9.0, 150.0, 320.0, white, 1.0),
    (18.0, 200.0, 350.0, _amber, 1.0),
    (27.0, 170.0, 300.0, white, 0.85),
    (36.0, 205.0, 345.0, _amber, 0.9),
    (45.0, 190.0, 268.0, white, 0.6),
    (45.0, 285.0, 340.0, _amber, 0.7),
  ]) {
    c.drawArc(Rect.fromCircle(center: pole, radius: r), from * math.pi / 180, (to - from) * math.pi / 180, false, pen(color.withValues(alpha: a), 3.6));
  }
  c.drawCircle(pole, 2.6, Paint()..color = white);
  const top = [Offset(3, 76), Offset(22, 64), Offset(40, 72), Offset(60, 60), Offset(78, 71), Offset(93, 64)];
  c.drawPath(Path()..addPolygon(const [...top, Offset(93, 80), Offset(3, 80)], true), Paint()..color = iconBackground);
  c.drawPath(Path()..addPolygon(top, false), pen(_amber, 3.8));
  c.restore();
}

/// Writes the app's logo, round on its night sky, as a PNG in `folder` and returns its path.
Future<String> writeLogo(String folder) async {
  const size = 512.0;
  final rec = PictureRecorder();
  final c = Canvas(rec)..drawOval(const Rect.fromLTWH(0, 0, size, size), Paint()..color = iconBackground);
  paintAppIcon(c, size, tile: false, art: 0.72);
  final img = await rec.endRecording().toImage(size.toInt(), size.toInt());
  final png = await img.toByteData(format: ImageByteFormat.png);
  final path = '$folder${Platform.pathSeparator}logo.png';
  await File(path).writeAsBytes(png!.buffer.asUint8List());
  return path;
}
