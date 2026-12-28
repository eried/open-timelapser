/// Small parts by themselves: what they work out from what they are given.
library;

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/about.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/ease.dart';
import 'package:opentimelapser/export_sheet.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/version.dart';

void main() {
  test('the version shown is the one the packages are named after', () {
    final spec = File('pubspec.yaml').readAsStringSync();
    expect(RegExp(r'^version:\s*([^+\s]+)', multiLine: true).firstMatch(spec)?[1], appVersion);
  });

  test('details for a report end with what went wrong last', () {
    final dir = Directory.systemTemp.createTempSync('otl-log');
    addTearDown(() => dir.deleteSync(recursive: true));
    final log = File('${dir.path}/log.txt');
    expect(reportOf('A system\nA card', log), 'Open Timelapser $appVersion\nA system\nA card');
    // The last one was cut off in the middle of a letter, as by the crash it tells of.
    log.writeAsBytesSync([...utf8.encode([for (var i = 1; i <= 100; i++) 'line $i'].join('\n')), 0xC3]);
    final lines = reportOf('A system', log).split('\n');
    expect((lines.length, lines[3]), (33, 'line 71'));
    expect(lines.last, startsWith('line 100'));
  });

  test('choices are written down and come back', () {
    addTearDown(() {
      palette.value = Palette.night;
      bringHow = 'copy';
      bringTo = exportTo = '';
      exportShort = 1080;
      exportFps = 30;
      exportRaw = false;
    });
    palette.value = Palette.day;
    bringHow = 'direct';
    bringTo = 'D:/photos';
    exportTo = 'D:/videos';
    exportShort = 2160;
    exportFps = 60;
    exportRaw = true;
    final written = jsonEncode(settingsNow());
    palette.value = Palette.night;
    bringHow = 'copy';
    bringTo = exportTo = '';
    exportShort = 1080;
    exportFps = 30;
    exportRaw = false;
    useSettings(jsonDecode(written) as Map);
    expect((palette.value, bringHow, bringTo), (Palette.day, 'direct', 'D:/photos'));
    expect((exportTo, exportShort, exportFps, exportRaw), ('D:/videos', 2160, 60, true));
    // A file from before, or one that was meddled with, changes only what it can.
    useSettings({'colours': 'night', 'export_short': 'large', 'bring_to': null});
    expect((palette.value, bringTo, exportShort), (Palette.night, 'D:/photos', 2160));
  });

  test('videos go to the folder Linux names, in its own language', () {
    final home = Directory.systemTemp.createTempSync('otl-home');
    addTearDown(() => home.deleteSync(recursive: true));
    final config = File('${home.path}/.config/user-dirs.dirs')..parent.createSync();
    String? at([Map<String, String> more = const {}]) => videosFolder({'HOME': home.path, ...more}, 'linux');
    expect(at(), isNull, reason: 'nothing is written down');
    config.writeAsStringSync('# made by the system\nXDG_MUSIC_DIR="\$HOME/Música"\nXDG_VIDEOS_DIR="\$HOME/Vídeos"\n');
    expect(at(), isNull, reason: 'not there');
    Directory('${home.path}/Vídeos').createSync();
    expect(at(), '${home.path}/Vídeos');
    // The home folder itself stands for no such folder.
    config.writeAsStringSync('XDG_VIDEOS_DIR="\$HOME/"\n');
    expect(at(), isNull);
    // Kept elsewhere, and a folder on another drive.
    final other = Directory('${home.path}/elsewhere')..createSync();
    File('${other.path}/user-dirs.dirs').writeAsStringSync('XDG_VIDEOS_DIR="${other.path}"\n');
    expect(at({'XDG_CONFIG_HOME': other.path}), other.path);
  });

  test('Windows says where its videos are', () {
    final at = videosFolder(Platform.environment);
    expect(at, isNotNull);
    expect(Directory(at!).existsSync(), isTrue);
  }, skip: Platform.isWindows ? false : 'only there');

  test('a place is read from what maps give, or not at all', () {
    for (final none in ['', 'Oslo', '69.65', '91, 10', '10, 181', '1, 2, 3', 'E 12']) {
      expect(placeOf(none), isNull, reason: none);
    }
    expect(placeOf('Latitude: 69.65 Longitude: 18.96'), [69.65, 18.96]);
    expect(placeOf('-33.45, -70.67'), [-33.45, -70.67]);
  });

  test('photos skipped are counted, not guessed', () {
    expect(skipped(30, 'crossfade'), 0);
    expect(skipped(45, 'crossfade'), closeTo(0, 0.01));
    expect(skipped(60, 'crossfade'), closeTo(0.5, 0.01));
    expect(skipped(82.13, 'crossfade'), closeTo(1 - 60 / 82.13, 0.02));
    expect(skipped(240, 'all'), 0);
    expect(skipped(480, 'all'), closeTo(0.5, 0.01));
    expect(skipped(120, 'crossfade'), closeTo(0.75, 0.01));
    expect(skipped(40, 'hold'), closeTo(0.25, 0.01));
    expect(skipped(120, 'trail'), closeTo(0, 0.01), reason: 'a trail holds on to the photos before');
    // Twice the pictures show twice the photos.
    expect(skipped(60, 'crossfade', 60), 0);
    expect(skippedText(0.02), isNull);
    expect(skippedText(0.5), 'At this speed about half the photos are skipped.');
  });

  test('sizes are compared with what the photos hold at that zoom', () {
    // Photos of 5888 all around, seen 80 degrees wide: worked out by hand.
    expect(enlarged(1920, 80, 5888, 360, round: true), closeTo(1.22, 0.02));
    expect(enlarged(3840, 80, 5888, 360, round: true), closeTo(2.44, 0.04));
    expect(enlarged(1920, 50, 5888, 360, round: true), closeTo(2.2, 0.03));
    // The whole of a flat photo, at its own size and at half.
    expect(enlarged(6000, 74, 6000, 74, round: false), closeTo(1, 1e-6));
    expect(enlarged(3000, 74, 6000, 74, round: false), closeTo(0.5, 1e-6));
  });

  test('a number typed beside a slider is the one shown there', () {
    for (final (unit, v, text) in const [
      (Unit.percent, 0.25, '25%'),
      (Unit(' photos', of: 2, from: 1), 3.0, '7 photos'),
      (Unit('x', digits: 2, power: true), 1.0, '2.00x'),
      (Unit(' s', of: 1 / 60, digits: 2), 12.0, '0.20 s'),
      (Unit.degrees, -0.2, '0°'),
    ]) {
      expect(unit.text(v), text);
      expect(unit.back(unit.shown(v)), closeTo(v, 1e-9), reason: text);
    }
  });

  test('every way to the next point can be drawn, from one end to the other', () {
    for (final k in {...eases.keys, ...keyEases.keys}) {
      expect(easeAt(k, 0), closeTo(0, 1e-9), reason: '$k');
      expect(easeAt(k, 1), closeTo(1, 1e-9), reason: '$k');
      for (var x = 0.0; x <= 1; x += 0.05) {
        expect(easeAt(k, x), inInclusiveRange(-0.01, 1.01), reason: '$k');
      }
    }
    // The same way has the same name in both lists.
    for (final k in eases.keys.whereType<String>().where(keyEases.containsKey)) {
      expect(eases[k], keyEases[k]);
    }
  });

  test('time that is left is said roughly', () {
    expect([for (final s in [40.0, 61.0, 3600.0, 7500.0]) roughly(s)], ['40 s', '2 min', '60 min', '2 h 5 min']);
  });
}
