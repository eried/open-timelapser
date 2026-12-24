/// A video is made while the user goes on editing. How it ended is told all the same.
library;

import 'dart:math' as math;

import 'package:flutter/services.dart' show MethodChannel;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/export_sheet.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  void running(int done, {int item = 1, int items = 1}) => e.emit({'event': 'export', 'state': 'running', 'item': item, 'items': items, 'done': done, 'total': 100, 'left': 9.0});
  void done(String path) => e.emit({
    'event': 'export', 'state': 'done', 'item': 1, 'items': 1, //
    'report': {'path': path, 'seconds': 3.3, 'took': 2.0, 'bytes': 9000000},
  });
  void idle() => e.emit({'event': 'export', 'state': 'idle'});

  /// Starts an export and closes its window.
  Future<void> away(WidgetTester t, {Size size = const Size(1480, 940)}) async {
    await begin(t, e, size: size);
    await t.tap(onPhone ? find.byTooltip('Export') : find.text('Export'));
    await t.pumpAndSettle();
    await t.tap(find.textContaining(RegExp(r'^Export (video|2 videos)$')));
    await t.pump();
    running(43);
    await t.pump();
    await t.tap(find.text('Keep editing'));
    await t.pumpAndSettle();
    expect(find.byType(ExportSheet), findsNothing);
  }

  testWidgets('a video that is ready after its window was closed is told, and shown there', (t) async {
    await away(t);
    // It is still being made, and the way back to it is where it was.
    expect(find.text('Exporting 43%'), findsOneWidget);
    running(50, item: 2, items: 2);
    await t.pump();
    expect(find.text('Exporting 75%'), findsOneWidget);
    done(r'C:\v\First night 9-16 1080x1920.mp4');
    idle();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(find.text('First night 9-16 1080x1920.mp4 is ready.'), findsOneWidget);
    expect(find.text('Show file'), findsOneWidget);
    expect(t.takeException(), isNull);
    // It waits for whoever was away from the screen.
    await t.pump(const Duration(minutes: 10));
    expect(find.text('Show file'), findsOneWidget);
    await t.tap(find.text('Video ready'));
    await t.pumpAndSettle();
    expect(find.text('Export ready'), findsOneWidget);
    expect(find.text('First night 9-16 1080x1920.mp4'), findsOneWidget);
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    // Seen once, it is old news.
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    expect(find.text('Export ready'), findsNothing);
    expect(find.textContaining(RegExp(r'^Export (video|2 videos)$')), findsOneWidget);
  });

  testWidgets('one that failed is told too, with the reason', (t) async {
    await away(t);
    e.emit({'event': 'export', 'state': 'failed', 'item': 1, 'items': 1, 'message': 'The disk is full.'});
    idle();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(find.text('The video could not be made. The disk is full.'), findsOneWidget);
    await t.tap(find.text('Export failed'));
    await t.pumpAndSettle();
    expect(find.text('The disk is full.'), findsOneWidget);
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('of two things said at once the later one is not lost', (t) async {
    await begin(t, e);
    sessionOf(t).notice
      ..value = 'First'
      ..value = 'Second';
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(find.text('Second'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('with its window open nothing is said twice', (t) async {
    await begin(t, e);
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    await t.tap(find.textContaining(RegExp(r'^Export (video|2 videos)$')));
    await t.pump();
    done(r'C:\v\a.mp4');
    idle();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(find.text('a.mp4'), findsOneWidget);
    expect(find.textContaining('is ready'), findsNothing);
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    expect(find.text('Export'), findsOneWidget);
  });

  test('the button of a notice can be read on it, in both colours', () {
    addTearDown(() => palette.value = Palette.night);
    for (final p in Palette.values) {
      palette.value = p;
      final n = appTheme().snackBarTheme;
      final (a, b) = (n.actionTextColor!.computeLuminance(), n.backgroundColor!.computeLuminance());
      expect((math.max(a, b) + 0.05) / (math.min(a, b) + 0.05), greaterThan(4.5), reason: p.name);
    }
  });

  testWidgets('on a phone the notice makes way for the tabs, and the button above still says it', (t) async {
    onPhone = true;
    addTearDown(() => onPhone = false);
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('opentimelapser/files'), (_) async => null);
    await away(t, size: const Size(411, 890));
    done('/storage/emulated/0/Movies/a.mp4');
    idle();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(find.text('a.mp4 is ready.'), findsOneWidget);
    await t.pump(const Duration(seconds: 11));
    await t.pumpAndSettle();
    expect(find.text('a.mp4 is ready.'), findsNothing);
    expect(find.byTooltip('Video ready'), findsOneWidget);
  });

  testWidgets('on a phone the gallery hears of the video, whatever is on the screen', (t) async {
    onPhone = true;
    addTearDown(() => onPhone = false);
    final said = <(String, Object?)>[];
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('opentimelapser/files'), (c) async {
      said.add((c.method, c.arguments));
      return c.method == 'made' ? 'content://media/7' : null;
    });
    await away(t, size: const Size(411, 890));
    expect(find.byTooltip('Exporting 43%'), findsOneWidget);
    done('/storage/emulated/0/Movies/a.mp4');
    idle();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    expect(said, [('made', '/storage/emulated/0/Movies/a.mp4')]);
    expect(find.text('a.mp4 is ready.'), findsOneWidget);
    expect(t.takeException(), isNull);
    await t.tap(find.text('Share'));
    await t.pump();
    expect(said.last, ('share', 'content://media/7'));
    await t.pumpAndSettle();
    await t.tap(find.byTooltip('Video ready'));
    await t.pumpAndSettle();
    // The window knows the address too, and does not tell the gallery again.
    await t.tap(find.descendant(of: find.byType(ExportSheet), matching: find.text('Play')));
    expect(said.last, ('play', 'content://media/7'));
    expect(said.where((c) => c.$1 == 'made'), hasLength(1));
  });
}
