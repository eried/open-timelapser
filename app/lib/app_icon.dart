/// The app icon, drawn in code so every size comes from one design.
library;

import 'dart:io';
import 'dart:math' as math;
import 'dart:ui';

/// Night black behind the icon, also the splash colour.
const iconBackground = Color(0xFF0B0D11);
const _amber = Color(0xFFF3AE4B);

/// Draws the icon in a square of [size]: stars turning around the pole over a ridge.
/// With [tile] it has its rounded dark tile. Without, the ridge runs on past the edges,
/// scaled by [art] around the centre (for Android's adaptive icon, whose edges get cut away).
void paintAppIcon(Canvas c, double size, {bool tile = true, double art = 1}) {
  c.save();
  c.scale(size / 96);
  if (tile) {
    final r = RRect.fromRectAndRadius(const Rect.fromLTWH(0, 0, 96, 96), const Radius.circular(22));
    c.clipRRect(r);
    c.drawRRect(r, _night);
  }
  _stars(c, art);
  c.restore();
}

final _night = Paint()..shader = Gradient.linear(const Offset(0, 0), const Offset(0, 96), const [Color(0xFF05070A), Color(0xFF1A2230)]);

void _stars(Canvas c, double art) {
  c.translate(48, 48);
  c.scale(art);
  c.translate(-48, -48);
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
    c.drawArc(Rect.fromCircle(center: pole, radius: r), from * math.pi / 180, (to - from) * math.pi / 180, false, pen(color.withValues(alpha: a), 3.4));
  }
  c.drawCircle(pole, 2.4, Paint()..color = white);
  // It goes on beyond the tile, for the shapes phones cut icons into.
  const top = [Offset(-40, 74), Offset(-20, 64), Offset(0, 78), Offset(22, 64), Offset(40, 72), Offset(60, 60), Offset(78, 71), Offset(96, 63), Offset(114, 74), Offset(136, 62)];
  final ground = Path()..addPolygon(const [...top, Offset(136, 140), Offset(-40, 140)], true);
  c.drawPath(ground, Paint()..color = const Color(0xFF05070A));
  c.drawPath(Path()..addPolygon(top, false), pen(_amber, 3.5));
}

/// Writes the app's logo, round on its night sky, as a PNG in `folder` and returns its path.
Future<String> writeLogo(String folder) async {
  const size = 512.0;
  final rec = PictureRecorder();
  paintAppIcon(Canvas(rec), size, tile: false);
  final img = await rec.endRecording().toImage(size.toInt(), size.toInt());
  final png = await img.toByteData(format: ImageByteFormat.png);
  final path = '$folder${Platform.pathSeparator}logo.png';
  await File(path).writeAsBytes(png!.buffer.asUint8List());
  return path;
}
