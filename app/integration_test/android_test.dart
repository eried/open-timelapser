/// Does a whole timelapse on a real Android phone: finds photos, opens every panel, plays,
/// records, exports, and turns a video and a camera clip into photos.
///
/// Build it with `tool/build_android.sh -t integration_test/android_test.dart` and start it with
/// `tool/tour_android.sh`, which also brings the photos and camera clips to work on. What
/// happens goes to the phone's log, in lines beginning with OTL; after `OTL shot <name>` the screen stands still for three seconds, for a picture of it.
library;

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart' show debugPrint;
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/export_sheet.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';

const own = '/storage/emulated/0/Android/data/org.opentimelapser.opentimelapser/files';

void say(String s) => debugPrint('OTL $s');

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;

  reportTestException = (d, name) => say('FAILED ${d.exceptionAsString()}\n${d.stack.toString().split('\n').take(12).join('\n')}');

  testWidgets('a whole timelapse on the phone', (t) async {
    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 16)));
        await t.pump();
      }
    }

    Future<void> until(String what, bool Function() f, {int seconds = 240}) async {
      final begun = DateTime.now();
      while (!f()) {
        if (DateTime.now().difference(begun).inSeconds > seconds) fail('waited too long for $what');
        await wait(100);
      }
      say('took ${DateTime.now().difference(begun).inMilliseconds} ms: $what');
    }

    Future<void> snap(String name) async {
      await wait(1200);
      say('shot $name');
      await wait(3000);
    }

    Future<void> tapIt(Finder f) async {
      await t.ensureVisible(f);
      await wait(200);
      await t.tap(f, warnIfMissed: false);
      await wait(400);
    }

    await t.runAsync(findPlaces);
    // Only what the app makes itself is open to it.
    for (final d in ['photos', 'clips', 'out', 'made']) {
      Directory('$own/$d').createSync(recursive: true);
    }
    say('waiting for photos');
    while (!File('$own/go').existsSync()) {
      await wait(200);
    }
    loadSettings();
    final engine = startEngine();
    say('engine ${engine.call('info')}');
    final events = <Json>[];
    engine.events.listen((e) {
      events.add(e);
      if (e['message'] != null) say('event $e');
    });
    bool seen(String event, [String? state]) => events.any((e) => e['event'] == event && (state == null || e['state'] == state));
    await t.pumpWidget(App(engine));
    await wait(1500);
    await snap('home-empty');

    Future<void> open(String folder) async {
      events.clear();
      engine.call('scan', {
        'folders': [folder],
      });
      await until('looking for photos', () => seen('sets'));
      await wait(1500);
    }

    // ---- 360 photos
    await open('$own/photos');
    await snap('found');
    events.clear();
    await tapIt(find.textContaining('photos over').first);
    await until('the first picture', () => engine.status().drawn > 0, seconds: 60);
    await snap('lining-up');
    await until('measuring and lining up', () => seen('ready'));
    await snap('editor');

    Future<void> rate(String name) async {
      engine.call('seek', {'t': 0.0});
      await wait(500);
      await tapIt(find.byTooltip('Play (Space)'));
      expect(engine.status().playing, isTrue);
      await wait(1500);
      final (a, at) = (engine.status().drawn, DateTime.now());
      await wait(6000);
      final n = engine.status().drawn - a;
      say('plays $name: ${(n * 1000 / DateTime.now().difference(at).inMilliseconds).toStringAsFixed(1)} pictures a second');
      await tapIt(find.byTooltip('Pause (Space)'));
      await wait(300);
    }

    // An earlier tour may have been cut short.
    engine.call('edit', {
      'patch': {
        'fx': {'star_trails': 0, 'clock': false},
        'pace': {'rate': 30.0},
        'view': {'projection': 'flat', 'aspect': 9 / 16, 'yaw': -38.0, 'pitch': 24.0, 'fov': 95.0},
      },
    });
    await wait(1000);
    await rate('upright');
    for (final k in PanelKind.values) {
      if (k != PanelKind.photos) await tapIt(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
      expect(t.takeException(), isNull, reason: '$k');
      await snap('panel-${k.name}');
    }

    // ---- sideways
    await SystemChrome.setPreferredOrientations([DeviceOrientation.landscapeLeft]);
    await wait(2500);
    await tapIt(find.byIcon(PanelKind.look.icon).last);
    engine.call('edit', {
      'patch': {
        'view': {'projection': 'flat', 'aspect': 16 / 9, 'yaw': -38.0, 'pitch': 24.0, 'fov': 95.0},
      },
    });
    await snap('sideways');
    await rate('sideways');
    await SystemChrome.setPreferredOrientations([DeviceOrientation.portraitUp]);
    await wait(2500);
    await snap('upright-wide');

    // ---- recording a move by hand and by turning
    await tapIt(find.byIcon(PanelKind.move.icon).last);
    await tapIt(find.text('Turn the phone to aim'));
    await wait(800);
    // The phone may lie still, so only that it is listened to can be checked.
    expect((engine.call('steer') as Json)['aim'], isTrue, reason: 'turning the phone aims the view');
    await snap('turning');
    engine.call('seek', {'t': 0.0});
    engine.call('record', {'on': true});
    await wait(1200);
    engine.look(-20, 20, 0, 80);
    await wait(700);
    engine.call('record', {'on': false});
    await until('the recorded move', () => ((engine.call('project') as Json)['edit']['takes'] as List).isNotEmpty, seconds: 10);
    await snap('recorded');
    engine.call('undo');
    await wait(500);

    // ---- work that is refused at once, after which Android must not end the app
    final session = t.widget<Editor>(find.byType(Editor)).session;
    engine.call('edit', {
      'patch': {
        'decisions': {for (var i = 0; i < session.model!.count; i++) '$i': false},
      },
    });
    await wait(500);
    session.startExport(const ['vertical'], '$own/out');
    session.tool('level', 'Levelling the horizon');
    await wait(3000);
    say('still there after work that was refused');
    engine.call('undo');
    await wait(500);

    // ---- effects, then exports
    engine.call('edit', {
      'patch': {
        'fx': {'star_trails': 20, 'clock': true},
        'pace': {'length': 4.0},
      },
    });
    await snap('star-trails');
    await rate('with star trails');

    Future<Json> export(String name, List<Object> presets) async {
      events.clear();
      engine.call('export', {'presets': presets, 'folder': '$own/out'});
      await until('export $name', () => seen('export', 'done') || seen('export', 'failed'), seconds: 900);
      final e = events.lastWhere((e) => e['state'] == 'done' || e['state'] == 'failed');
      expect(e['state'], 'done', reason: '$e');
      say('exported $name ${e['report']}');
      return e['report'] as Json;
    }

    final first = await export('1080p with trails and clock', [
      {'preset': 'vertical', 'w': 1920, 'h': 1080, 'name': 'trails'},
    ]);
    engine.call('edit', {
      'patch': {
        'fx': {'star_trails': 0, 'clock': false},
      },
    });
    await export('4K', [
      {'preset': 'vertical', 'w': 3840, 'h': 2160, 'name': 'large'},
    ]);
    await export('the whole 360', ['full360']);

    // ---- the export sheet, as a person sees it, into the gallery's folder
    await tapIt(find.byTooltip('Export'));
    await snap('export-sheet');
    await tapIt(find.text('Export video'));
    await wait(1500);
    await snap('exporting');
    await until('the export from its sheet', () => find.text('Export ready').evaluate().isNotEmpty || find.text('Not everything worked').evaluate().isNotEmpty, seconds: 600);
    expect(find.text('Export ready'), findsOneWidget);
    await until('the gallery', () => find.text('Share').evaluate().isNotEmpty, seconds: 20);
    await snap('export-ready');
    say('gallery folder ${defaultFolder()}: ${Directory(defaultFolder()).listSync().map((f) => f.path.split('/').last).toList()}');
    await tapIt(find.text('Done'));

    // ---- a video into photos
    events.clear();
    say('video ${engine.call('video_info', {'path': first['path']})}');
    engine.call('import_video', {'path': first['path'], 'every': 5, 'to': '$own/made'});
    await until('a video into photos', () => seen('import_video', 'done') || seen('import_video', 'failed'), seconds: 120);
    expect(seen('import_video', 'done'), isTrue, reason: '$events');

    // ---- a camera clip into photos
    final clips = Directory('$own/clips');
    if (clips.existsSync()) {
      for (final f in clips.listSync().whereType<File>().where((f) => f.path.endsWith('.OSV'))) {
        events.clear();
        try {
          say('clip ${engine.call('video_info', {'path': f.path})}');
        } on EngineError catch (e) {
          // Some chips can't decode videos this large, and the app must say so up front.
          expect(e.message, contains("video chip can't read"));
          say('clip refused: ${e.message}');
          continue;
        }
        engine.call('import_video', {'path': f.path, 'every': 1, 'to': '$own/made'});
        await until('a camera clip into photos', () => seen('import_video', 'done') || seen('import_video', 'failed'), seconds: 1500);
        expect(seen('import_video', 'done'), isTrue, reason: '${events.last}');
        await wait(2000);
      }
    }

    // ---- back home
    await t.binding.handlePopRoute();
    await wait(1500);
    // Opened again, its picture is there from the start.
    await until('the opening picture', () => (engine.call('projects') as List).any((p) => (p as Map)['first'] != null), seconds: 20);
    expect(find.byType(Editor), findsNothing);
    await snap('home');
    say('finished');
  }, timeout: const Timeout(Duration(minutes: 60)));
}
