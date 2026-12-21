/// The app icon, drawn in code so every size comes from one design.
library;

import 'dart:io';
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
  // A night deck: slides going back in time up and to the left, each a night
  // scene, fading as they go; the newest in front with mountains and stars.
  const shades = [_amber, Color(0xFFB9843D), Color(0xFF7A5A2A), Color(0xFF4A3A20)];
  const fade = [1.0, .7, .45, .3];
  for (final i in [3, 2, 1, 0]) {
    final x = 34.0 - 6 * i, y = 38.0 - 6 * i;
    const w = 44.0, h = 34.0;
    final slide = RRect.fromRectAndRadius(Rect.fromLTWH(x, y, w, h), const Radius.circular(4));
    c.drawRRect(slide, Paint()..color = iconBackground);
    c.save();
    c.clipRRect(RRect.fromRectAndRadius(Rect.fromLTWH(x + 2, y + 2, w - 4, h - 4), const Radius.circular(2)));
    final scene = Paint()..color = shades[i].withValues(alpha: fade[i]);
    if (i == 0) {
      c.drawPath(
        Path()
          ..moveTo(x, y + h * .78)
          ..relativeLineTo(w * .25, -h * .24)
          ..relativeLineTo(w * .17, h * .12)
          ..relativeLineTo(w * .22, -h * .26)
          ..relativeLineTo(w * .36, h * .32)
          ..lineTo(x + w, y + h)
          ..lineTo(x, y + h)
          ..close(),
        scene,
      );
      for (final (sx, sy, r) in [(.28, .24, 1.6), (.55, .16, 1.2), (.74, .3, 1.4)]) {
        c.drawCircle(Offset(x + w * sx, y + h * sy), r, scene);
      }
    } else {
      c.drawPath(
        Path()
          ..moveTo(x, y + 26)
          ..relativeLineTo(11, -8)
          ..relativeLineTo(7, 5)
          ..relativeLineTo(10, -9)
          ..relativeLineTo(16, 12)
          ..lineTo(x + w, y + h)
          ..lineTo(x, y + h)
          ..close(),
        scene,
      );
    }
    c.restore();
    c.drawRRect(
      slide,
      i == 0
          ? pen(3.5)
          : (Paint()
              ..color = shades[i]
              ..style = PaintingStyle.stroke
              ..strokeWidth = i > 1 ? 2 : 2.5),
    );
  }
  c.restore();
}

/// Writes the app's logo, without its tile, as a PNG in `folder` and returns its path.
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
