/// Walks through the AI in-betweens in the real app and photographs each step. Run it on a
/// copy of the library (OTL_LIBRARY) with OTL_EXPORTS set: it leaves photos out, makes AI
/// pictures, exports a short video and turns that video into photos.
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/gap_explorer.dart';
import 'package:opentimelapser/main.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final shot = Platform.environment['OTL_TOUR_SHOT'];
  final out = Platform.environment['OTL_TOUR_OUT'];
  final exports = Platform.environment['OTL_EXPORTS'];

  testWidgets('ai', (t) async {
    final log = File('$out/log.txt')..writeAsStringSync('');
    void say(String s) => log.writeAsStringSync('${DateTime.now().toIso8601String().substring(11, 19)} $s\n', mode: FileMode.append);

    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    Future<void> snap(String name) async {
      await wait(1500);
      await t.runAsync(() => Process.run(shot!, ['$out/$name.png']));
      say('shot $name');
    }

    Future<void> tapIt(Finder f) async {
      await t.ensureVisible(f);
      await t.tap(f, warnIfMissed: false);
      await wait(400);
    }

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    await tapIt(find.textContaining('photos over').first);
    await wait(12000);
    final s = t.widget<Editor>(find.byType(Editor)).session;
    say('ai there: ${s.model!.ai}');

    Future<int> madeAll(String what, int minutes) async {
      final begun = DateTime.now();
      final end = begun.add(Duration(minutes: minutes));
      while (DateTime.now().isBefore(end)) {
        await wait(1000);
        if (!s.ai.value.running && (s.model!.raw['ai_wanted'] as int? ?? 0) == 0) break;
      }
      final took = DateTime.now().difference(begun).inSeconds;
      say('$what: wanted ${s.model!.raw['ai_wanted']} after $took s');
      return took;
    }

    // A gap of two photos filled by AI. The Photos panel is open at the start.
    s.edit({
      'decisions': {'200': false, '201': false},
      'gaps': {'200': 'ai'},
    });
    await wait(1500);
    await snap('a-photos-making');
    await madeAll('gap', 3);
    s.seekPhoto(200);
    await wait(2500);
    await snap('b-gap-ai');

    // The explorer for that gap.
    final gap = (s.model!.raw['gaps'] as List).cast<Map>().firstWhere((g) => g['at'] == 200);
    final ctx = t.element(find.byType(Editor));
    GapExplorer.show(ctx, s, Map<String, dynamic>.from(gap));
    await wait(12000);
    await snap('c-explorer');
    await t.binding.handlePopRoute();
    await wait(800);

    // Smoothing: one AI picture between each two photos, 150 to 170.
    s.edit({
      'smooth': [
        {'from': 150, 'to': 170, 'per': 1},
      ],
    });
    s.showManager(true, show: 'all');
    s.seekPhoto(160);
    await wait(2000);
    await snap('d-smoothing');
    await madeAll('smoothing', 6);
    s.seekPhoto(160.5);
    await wait(2500);
    await snap('e-smoothed');
    s.showManager(false);

    // Export uses them.
    s.engine.call('export', {
      'presets': [
        {'preset': 'vertical', 'w': 720, 'h': 1280, 'name': '9-16'},
      ],
      'folder': exports,
    });
    final end = DateTime.now().add(const Duration(minutes: 6));
    while (DateTime.now().isBefore(end)) {
      await wait(1000);
      final e = s.export.value;
      if (!e.running && (e.done.isNotEmpty || e.failed.isNotEmpty)) break;
    }
    final e = s.export.value;
    say('export done ${e.done.length} failed ${e.failed}');
    final video = e.done.isEmpty ? null : e.done.first['path'] as String;
    say('video $video');

    // That video turned into photos.
    if (video != null) {
      s.engine.call('import_video', {'path': video, 'every': 10});
      final end = DateTime.now().add(const Duration(minutes: 3));
      while (DateTime.now().isBefore(end) && !{'done', 'failed'}.contains(s.video.value['state'])) {
        await wait(500);
      }
      say('import ${s.video.value}');
      await wait(2000);
      say('sets ${s.sets?.map((x) => '${x['count']} photos ${x['width']}x${x['height']}').join(', ')}');
    }
  }, skip: shot == null || out == null || exports == null, timeout: const Timeout(Duration(minutes: 25)));
}
