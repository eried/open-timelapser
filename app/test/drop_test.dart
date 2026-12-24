/// Folders, videos and songs dropped on the window.
library;

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/drop.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/main.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> start(WidgetTester t, {bool open = false}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    if (open) {
      e.call('open', {'set': 'a'});
      await t.pump();
      await t.pump(const Duration(seconds: 1));
    }
    e.calls.clear();
  }

  /// What the window tells the app.
  Future<void> window(WidgetTester t, String what, Object? how) async {
    await t.binding.defaultBinaryMessenger.handlePlatformMessage('opentimelapser/drop', const StandardMethodCodec().encodeMethodCall(MethodCall(what, how)), (_) {});
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
  }

  test('photos and several files stand for their folders, one video for itself', () {
    List<String>? of(List<String> l) => foldersOf(l, isFolder: (f) => !f.contains('.'))?.map((f) => f.replaceAll(r'\', '/')).toList();
    expect(of(['/n/one']), ['/n/one']);
    expect(of(['/n/one', '/n/two']), ['/n/one', '/n/two']);
    expect(of(['/n/a.JPG']), ['/n']);
    expect(of(['/n/a.jpg', '/n/b.jpeg', '/m/c.jpg']), ['/n', '/m']);
    expect(of(['/n/a.OSV', '/n/b.OSV']), ['/n']);
    expect(of(['/n/a.OSV']), isNull);
    expect(of(['/n/a.mp4']), isNull);
  });

  testWidgets('a folder dropped on the start page is looked through', (t) async {
    final folder = Directory.systemTemp.createTempSync('otl');
    addTearDown(folder.deleteSync);
    await start(t);
    expect(find.textContaining('or drop it here'), findsOneWidget);
    await window(t, 'drop', [folder.path]);
    expect(e.made('scan').single['folders'], [folder.path]);
    // While it looks, the next one waits.
    await window(t, 'drop', [folder.path]);
    expect(e.made('scan'), hasLength(1));
  });

  testWidgets('a camera clip dropped on the start page opens its import', (t) async {
    await start(t);
    await window(t, 'drop', ['/clips/one.OSV']);
    expect(find.byType(VideoImport), findsOneWidget);
    expect(e.made('video_info').single['path'], '/clips/one.OSV');
    // The question on top is answered first.
    await window(t, 'over', true);
    expect(find.text('Drop a folder, a video or an Osmo clip'), findsNothing);
    await window(t, 'drop', ['/clips/two.OSV']);
    expect(find.byType(VideoImport), findsOneWidget);
    expect(e.made('video_info'), hasLength(1));
  });

  testWidgets('a song dropped on an open timelapse becomes its music', (t) async {
    await start(t, open: true);
    await window(t, 'over', true);
    expect(find.text('Drop a song'), findsOneWidget);
    await window(t, 'over', false);
    expect(find.text('Drop a song'), findsNothing);
    await window(t, 'drop', ['/music/night.mp3']);
    expect(e.made('tool').single, {'op': 'tool', 'name': 'song', 'path': '/music/night.mp3'});
    expect(find.text('Choose a song'), findsOneWidget, reason: 'the panel with the music is open');
  });

  testWidgets('a folder dropped on an open timelapse leaves it open', (t) async {
    await start(t, open: true);
    await window(t, 'drop', ['/photos/a.jpg']);
    expect(e.made('scan'), isEmpty);
    expect(e.made('close'), isEmpty);
    expect(find.textContaining('All projects'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('it shows where things go while they are held over the window', (t) async {
    await start(t);
    await window(t, 'over', true);
    expect(find.text('Drop a folder, a video or an Osmo clip'), findsOneWidget);
    await window(t, 'over', false);
    expect(find.text('Drop a folder, a video or an Osmo clip'), findsNothing);
    unawaited(showDialog<void>(context: t.element(find.byType(Home)), builder: (_) => const AlertDialog(title: Text('A question'))));
    await t.pumpAndSettle();
    await window(t, 'over', true);
    expect(find.text('Drop a folder, a video or an Osmo clip'), findsNothing);
  });
}
