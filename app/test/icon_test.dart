// Writes the app icon files when OTL_ICON is set to the app folder:
//   OTL_ICON=. flutter test test/icon_test.dart
// then run tool/make_ico.py for the Windows icon.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/app_icon.dart';

Future<List<int>> png(double size, {bool tile = true, double art = 0.8}) async {
  final rec = ui.PictureRecorder();
  paintAppIcon(ui.Canvas(rec), size, tile: tile, art: art);
  final img = await rec.endRecording().toImage(size.round(), size.round());
  final b = await img.toByteData(format: ui.ImageByteFormat.png);
  return b!.buffer.asUint8List();
}

void main() {
  final out = Platform.environment['OTL_ICON'];

  test('the icon draws at every size', () async {
    for (final s in [16.0, 48, 432]) {
      expect((await png(s.toDouble())).length, greaterThan(60));
    }
  });

  test('write icon files', () async {
    final res = '$out/android/app/src/main/res';
    const dens = {'mdpi': 1.0, 'hdpi': 1.5, 'xhdpi': 2.0, 'xxhdpi': 3.0, 'xxxhdpi': 4.0};
    for (final e in dens.entries) {
      await File('$res/mipmap-${e.key}/ic_launcher.png').writeAsBytes(await t(48 * e.value));
      // Adaptive foreground: 108 dp, only the middle 66 dp is sure to show.
      await File('$res/mipmap-${e.key}/ic_launcher_foreground.png').writeAsBytes(await png(108 * e.value, tile: false, art: 0.54));
    }
    // The splash shows a circle of 192 dp out of 288, and the drawing stays well inside.
    Directory('$res/drawable-xxhdpi').createSync(recursive: true);
    await File('$res/drawable-xxhdpi/splash.png').writeAsBytes(await png(864, tile: false, art: 0.46));
    Directory('$out/build/icon').createSync(recursive: true);
    for (final s in [16, 20, 24, 32, 40, 48, 64, 128, 256]) {
      await File('$out/build/icon/$s.png').writeAsBytes(await t(s.toDouble()));
    }
    Directory('$out/linux/icons').createSync(recursive: true);
    for (final s in [48, 128, 256, 512]) {
      await File('$out/linux/icons/$s.png').writeAsBytes(await t(s.toDouble()));
    }
    for (final s in [16, 32, 64, 128, 256, 512, 1024]) {
      await File('$out/macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_$s.png').writeAsBytes(await t(s.toDouble()));
    }
  }, skip: out == null ? 'set OTL_ICON to write the files' : false);
}

Future<List<int>> t(double s) => png(s);
