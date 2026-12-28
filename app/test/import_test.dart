/// The start screen: what a look found, and videos and clips on their way to become photos.
library;

import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/session.dart' show Session;
import 'package:opentimelapser/style.dart' show Wordmark;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());
  tearDown(() {
    onPhone = false;
    bringTo = '';
  });

  Future<Session> start(WidgetTester t, {Size size = const Size(1480, 940), double letters = 1}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    t.platformDispatcher.textScaleFactorTestValue = letters;
    addTearDown(t.view.reset);
    addTearDown(t.platformDispatcher.clearAllTestValues);
    await t.pumpWidget(App(e));
    await t.pump();
    e.calls.clear();
    return t.widget<Home>(find.byType(Home)).session;
  }

  Future<void> open(WidgetTester t, Session s, String path) async {
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, path));
    await t.pumpAndSettle();
  }

  Json clip(int n, {double every = 5, Json more = const {}}) => {
    'path': 'E:/c/CAM_2026092422063${n}_001${n}_D.OSV',
    'name': 'CAM_2026092422063${n}_001${n}_D.OSV',
    'frames': 1000 * n,
    'interval_s': every,
    'start': '2026-09-24 22:0$n',
    'thumb': 'nowhere.jpg',
    ...more,
  };
  void found(List<Json> clips, {List<Json> sets = const [], Json? others}) => e.emit({'event': 'sets', 'sets': sets, 'clips': clips, 'others': ?others});
  Finder inWindow(Finder f) => find.descendant(of: find.byType(VideoImport), matching: f);
  final go = find.widgetWithText(FilledButton, 'Import and convert');

  testWidgets('an import counts as running from the press on, so a phone is kept awake', (t) async {
    final s = await start(t);
    await open(t, s, 'E:/c/long.OSV');
    await t.tap(go);
    await t.pump();
    expect(s.video.value['state'], 'running');
    expect(s.lost, isNotNull);
  });

  testWidgets('why an import failed stays in its window until the next try', (t) async {
    final s = await start(t);
    await open(t, s, r'C:\v\clip.mp4');
    await t.tap(go);
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'failed', 'message': 'The disk is full.'});
    await t.pump();
    expect(inWindow(find.text('The disk is full.')), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
    await t.pump(const Duration(seconds: 1));
    expect(inWindow(find.text('The disk is full.')), findsOneWidget);
    // Said once, not behind the window too.
    expect(find.byType(SnackBar), findsNothing);
    await t.tap(go);
    await t.pump();
    expect(find.text('The disk is full.'), findsNothing);
  });

  testWidgets('an import goes on behind the start page, which shows it and can stop it', (t) async {
    final s = await start(t);
    e.emit({'event': 'import_video', 'state': 'running', 'done': 30, 'total': 300});
    await t.pump();
    expect(find.text('Reading the video, 30 of 300'), findsOneWidget);
    // Pressed, its window is there again, once.
    await t.tap(find.text('Reading the video, 30 of 300'));
    await t.pumpAndSettle();
    expect(inWindow(find.text('Reading the video, 30 of 300')), findsOneWidget);
    expect(find.text('Reading the video, 30 of 300'), findsOneWidget);
    await t.tap(find.text('Hide'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(find.byType(VideoImport), findsNothing);
    await t.tap(find.text('Stop'));
    await t.pump();
    expect(e.made('import_video_stop'), hasLength(1));
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect(find.textContaining('Reading the video'), findsNothing);
    expect(s.video.value['state'], isNot('running'));
  });

  testWidgets('on a phone, Back hides a running import and the start page brings it back', (t) async {
    onPhone = true;
    final s = await start(t, size: const Size(411, 890));
    await open(t, s, 'E:/c/long.OSV');
    await t.tap(go);
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'running', 'done': 30, 'total': 1674});
    await t.pump();
    await t.binding.handlePopRoute();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(find.byType(VideoImport), findsNothing);
    expect(find.byType(Home), findsOneWidget);
    await t.tap(find.text('Joining the two lenses, 30 of 1674'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(inWindow(find.text('Stop')), findsOneWidget);
    expect(inWindow(find.byType(LinearProgressIndicator)), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('an import that ends just as its window is hidden leaves the start page alone', (t) async {
    final s = await start(t);
    await open(t, s, 'E:/c/long.OSV');
    await t.tap(go);
    await t.pump();
    await t.tap(find.text('Hide'));
    await t.pump();
    // The window is still fading out.
    await t.pump(const Duration(milliseconds: 30));
    expect(find.byType(VideoImport), findsOneWidget);
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/a'});
    await t.pumpAndSettle();
    expect(find.byType(VideoImport), findsNothing);
    expect(find.byType(Home), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('a failed import nobody watched is still told on the start page', (t) async {
    await start(t);
    e.emit({'event': 'import_video', 'state': 'failed', 'message': 'The disk is full.'});
    await t.pump();
    await t.pump(const Duration(seconds: 10));
    await t.pump(const Duration(seconds: 1));
    expect(find.text('The disk is full.'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Close this message'));
    await t.pump();
    expect(find.text('The disk is full.'), findsNothing);
  });

  testWidgets('the import window names the folder the photos go to, and asks about the room there', (t) async {
    bringTo = 'D:/night photos';
    final s = await start(t);
    await open(t, s, r'C:\v\clip.mp4');
    expect(find.text('D:/night photos'), findsOneWidget);
    expect(find.text('Choose folder'), findsOneWidget);
    expect(e.made('video_info').last['to'], 'D:/night photos');
    await t.tap(find.text('Use the library'));
    await t.pump();
    expect(find.text('D:/night photos'), findsNothing);
    expect(e.made('video_info').last.containsKey('to'), isFalse);
    await t.tap(go);
    await t.pump();
    expect(e.made('import_video').single.containsKey('to'), isFalse);
  });

  testWidgets('a found clip can be read on a phone', (t) async {
    onPhone = true;
    for (final size in const [Size(411, 890), Size(360, 640)]) {
      await start(t, size: size);
      found([clip(1)]);
      await t.pump();
      expect(t.takeException(), isNull, reason: '$size');
      final when = find.textContaining(RegExp(r'22:01$'));
      await t.ensureVisible(when);
      expect(t.getSize(when).height, lessThan(25), reason: '$size');
      // As wide as its words, not as the screen.
      expect(t.getSize(find.widgetWithText(OutlinedButton, 'Import and convert')).width, lessThan(200), reason: '$size');
      expect(t.getSize(find.byType(Wordmark)).height, lessThan(45), reason: 'the name on one line at $size');
      // Written like every other date.
      expect(find.text('24 September 2026, 22:01'), findsOneWidget);
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the windows for cards and videos scroll where they do not fit', (t) async {
    onPhone = true;
    for (final (size, letters) in const [(Size(890, 390), 1.0), (Size(360, 640), 1.3)]) {
      final s = await start(t, size: size, letters: letters);
      unawaited(showDialog<void>(context: t.element(find.byType(Home)), builder: (_) => BringDialog(s, FakeEngine.set(card: true))));
      await t.pumpAndSettle();
      expect(t.takeException(), isNull, reason: 'card at $size');
      await t.ensureVisible(find.text('Choose folder'));
      await t.pumpAndSettle();
      expect(find.text('Choose folder').hitTestable(), findsOneWidget, reason: 'card at $size');
      Navigator.of(t.element(find.byType(BringDialog))).pop();
      await t.pumpAndSettle();
      await open(t, s, 'E:/c/long.OSV');
      expect(t.takeException(), isNull, reason: 'clip at $size');
      await t.ensureVisible(find.text('Choose folder'));
      await t.pumpAndSettle();
      expect(find.text('Choose folder').hitTestable(), findsOneWidget, reason: 'clip at $size');
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('photos made from a video are not one every 0 s', (t) async {
    await start(t);
    found(const [], sets: [
      {...FakeEngine.set(), 'interval': 0.1667},
    ]);
    await t.pump();
    expect(find.textContaining('one every 0.17 s'), findsOneWidget);
  });

  testWidgets('a card with only clips does not say there is nothing', (t) async {
    await start(t);
    found([clip(1)]);
    await t.pump();
    expect(find.text('No timelapses here'), findsNothing);
    expect(find.textContaining('three or more photos'), findsNothing);
    expect(find.text('Camera clips'), findsOneWidget);
  });

  testWidgets('a folder without a timelapse says what is in it instead', (t) async {
    await start(t);
    found(const [], others: {'ARW': 480, 'JPG': 12, 'XMP': 480});
    await t.pump();
    expect(find.text('No timelapses here'), findsOneWidget);
    expect(find.text('480 ARW photos here. Only JPG works, so export them as JPG first.'), findsOneWidget);
    expect(find.text('12 JPG photos here, but not at a steady pace.'), findsOneWidget);
    expect(find.textContaining('XMP'), findsNothing);
    expect(find.textContaining('three or more photos'), findsNothing);
    // Nothing to say about files that are no pictures.
    found(const [], others: {'TXT': 3});
    await t.pump();
    expect(find.textContaining('three or more photos'), findsOneWidget);
  });

  testWidgets('an ordinary video from the camera keeps one picture in 30, a timelapse clip all', (t) async {
    e.clip = {'interval_s': 1 / 30, 'fps': 30.0, 'frames': 2662};
    final s = await start(t);
    await open(t, s, 'E:/c/ordinary.OSV');
    expect(find.text('Makes 89 photos.'), findsOneWidget);
    Navigator.of(t.element(find.byType(VideoImport))).pop();
    await t.pumpAndSettle();
    e.clip = {};
    await open(t, s, 'E:/c/timelapse.OSV');
    expect(find.text('Makes 1,674 photos.'), findsOneWidget);
  });

  testWidgets('a guessed time between the photos of a clip can be put right', (t) async {
    e.clip = {'guessed': true, 'interval_s': 26.0};
    final s = await start(t);
    await open(t, s, 'E:/c/long.OSV');
    final field = inWindow(find.byType(TextField));
    expect(field, findsOneWidget);
    expect(t.widget<TextField>(field).controller!.text, '26.0');
    await t.enterText(field, '5');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pump();
    await t.tap(go);
    await t.pump();
    expect(e.made('import_video').single['interval_s'], 5);
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('a clip whose pace is known asks nothing about it', (t) async {
    final s = await start(t);
    await open(t, s, 'E:/c/long.OSV');
    expect(inWindow(find.byType(TextField)), findsNothing);
    await t.tap(go);
    await t.pump();
    expect(e.made('import_video').single.containsKey('interval_s'), isFalse);
  });

  testWidgets('a clip imported before is marked, and opens what was made of it', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'id': 'night-1', 'name': 'Night one', 'thumb': 'nowhere.jpg', 'strip': <String>[], 'folder': r'C:\lib\photos\CAM 1'},
    ];
    e.clip = {'imported': 1674, 'folder': 'C:/lib/photos/CAM 1'};
    final s = await start(t);
    found([
      clip(1, more: {'imported': 1000, 'folder': 'C:/lib/photos/CAM 1'}),
      clip(2, more: {'imported': 2000, 'folder': 'C:/lib/photos/CAM 2'}),
    ]);
    await t.pump();
    expect(find.textContaining('Imported'), findsNWidgets(2));
    await t.tap(find.widgetWithText(OutlinedButton, 'Open').first);
    await t.pump();
    expect(e.made('open').single['project'], 'night-1');
    await t.pumpAndSettle();
    s.closeProject();
    await t.pumpAndSettle();
    // Without a project it is looked for, and doing it again is a choice that knows better.
    await t.tap(find.widgetWithText(OutlinedButton, 'Open').last);
    await t.pump();
    expect(e.made('scan').single['folders'], ['C:/lib/photos/CAM 2']);
    found(const []);
    await open(t, s, 'E:/c/long.OSV');
    expect(find.text('Imported before, 1,674 photos.'), findsOneWidget);
    expect(go, findsOneWidget);
  });

  testWidgets('an import with something to say stays until it was read', (t) async {
    final s = await start(t);
    await open(t, s, 'E:/c/long.OSV');
    await t.tap(go);
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/a', 'made': 1674, 'wanted': 1674, 'dim': true});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    expect(inWindow(find.textContaining('too dark to line up its two lenses well')), findsOneWidget);
    await t.tap(inWindow(find.text('Done')));
    await t.pumpAndSettle();
    expect(find.byType(VideoImport), findsNothing);
    expect(find.textContaining('too dark'), findsNothing);

    await open(t, s, 'E:/c/long.OSV');
    await t.tap(go);
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/a', 'made': 400, 'wanted': 1674});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    expect(inWindow(find.textContaining('Only 400 of 1,674 photos could be read.')), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('several clips are imported one after the other, and what failed is told at the end', (t) async {
    await start(t);
    found([clip(1), clip(2), clip(3, every: 1 / 30)]);
    await t.pump();
    await t.tap(find.text('Choose several'));
    await t.pump();
    expect(find.widgetWithText(OutlinedButton, 'Import and convert'), findsNothing);
    for (final i in [0, 1, 2]) {
      await t.ensureVisible(find.byType(Checkbox).at(i));
      await t.tap(find.byType(Checkbox).at(i));
      await t.pump();
    }
    // 1,000 and 2,000 photos, and one in 30 of the ordinary video.
    expect(find.textContaining('3,100 photos'), findsOneWidget);
    expect(find.textContaining(RegExp(r'32\.[56] GB')), findsOneWidget);
    await t.tap(find.byType(Checkbox).at(1));
    await t.pump();
    await t.ensureVisible(find.text('Import 2 clips'));
    await t.tap(find.text('Import 2 clips'));
    await t.pump();
    List<Json> asked() => e.made('import_video');
    expect(asked(), hasLength(1));
    expect((asked().last['path'], asked().last['every']), (clip(1)['path'], 1));
    expect(find.byType(Checkbox), findsNothing);
    e.emit({'event': 'import_video', 'state': 'running', 'done': 30, 'total': 1000});
    await t.pump();
    expect(find.textContaining('Clip 1 of 2'), findsOneWidget);
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/1', 'made': 1000, 'wanted': 1000});
    await t.pump();
    expect(asked(), hasLength(2));
    expect((asked().last['path'], asked().last['every']), (clip(3)['path'], 30));
    e.emit({'event': 'import_video', 'state': 'failed', 'message': 'The disk is full.'});
    await t.pump();
    await t.pump(const Duration(seconds: 10));
    await t.pump(const Duration(seconds: 1));
    expect(asked(), hasLength(2));
    expect(find.textContaining('1 of 2 clips'), findsOneWidget);
    expect(find.textContaining('CAM_20260924220633_0013_D.OSV: The disk is full.'), findsOneWidget);
  });

  testWidgets('Stop ends all clips that were asked for', (t) async {
    await start(t);
    found([clip(1), clip(2)]);
    await t.pump();
    await t.tap(find.text('Choose several'));
    await t.pump();
    await t.tap(find.byType(Checkbox).at(0));
    await t.pump();
    await t.tap(find.byType(Checkbox).at(1));
    await t.pump();
    await t.ensureVisible(find.text('Import 2 clips'));
    await t.tap(find.text('Import 2 clips'));
    await t.pump();
    await t.ensureVisible(find.text('Stop'));
    await t.tap(find.text('Stop'));
    // One more photo while it stops: the dropped clip is not counted any more.
    e.emit({'event': 'import_video', 'state': 'running', 'done': 31, 'total': 1000});
    await t.pump();
    expect(find.text('Joining the two lenses, 31 of 1000'), findsOneWidget);
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect(e.made('import_video'), hasLength(1));
    expect(find.text('Stop'), findsNothing);
  });

  testWidgets('a clip asked for right after Stop still gets its turn', (t) async {
    final s = await start(t);
    s.imports.add([{'path': 'E:/c/a.OSV', 'every': 1}, {'path': 'E:/c/b.OSV', 'every': 1}]);
    await t.pump();
    await t.tap(find.text('Stop'));
    s.imports.add([{'path': 'E:/c/c.OSV', 'every': 1}]);
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect([for (final i in e.made('import_video')) i['path']], ['E:/c/a.OSV', 'E:/c/c.OSV']);
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/c'});
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('The photos are ready, under Recent.'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('one of several that ends by itself does not end the others', (t) async {
    final s = await start(t);
    s.imports.add([{'path': 'E:/c/a.OSV', 'every': 1}, {'path': 'E:/c/b.OSV', 'every': 1}]);
    await t.pump();
    // The engine says this when its work crashed.
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect(e.made('import_video'), hasLength(2));
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/b'});
    await t.pump();
    expect(find.textContaining('1 of 2 clips are ready'), findsOneWidget);
    expect(find.textContaining('a.OSV: It could not be finished.'), findsOneWidget);
  });

  List<Json> clipsOf(String names) => [for (final n in names.split('')) {'path': 'E:/c/$n.OSV', 'every': 1}];

  testWidgets('Stop does not take away what the clips before had to say', (t) async {
    final s = await start(t);
    s.imports.add(clipsOf('abc'));
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/a', 'dim': true});
    await t.pump();
    await t.tap(find.text('Stop'));
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect(e.made('import_video'), hasLength(2));
    expect(find.text('Stop'), findsNothing);
    // The stopped ones do not count, so nothing about one of several comes first.
    expect(find.textContaining(RegExp(r'^a\.OSV: This clip is too dark')), findsOneWidget);
  });

  testWidgets('what ends behind the window of another clip is still told on the start page', (t) async {
    final s = await start(t);
    for (final first in [
      {'state': 'done', 'folder': 'C:/lib/a', 'dim': true},
      {'state': 'failed', 'message': 'The clip is damaged.'},
    ]) {
      s.imports.add(clipsOf('ab'));
      e.emit({'event': 'import_video', 'state': 'running', 'done': 3, 'total': 100});
      await open(t, s, 'E:/c/c.OSV');
      e
        ..emit({'event': 'import_video', ...first})
        ..emit({'event': 'import_video', 'state': 'failed', 'message': 'The card came loose.'});
      await t.pump();
      expect(go, findsOneWidget);
      expect(inWindow(find.textContaining('came loose')), findsNothing);
      await t.tap(find.text('Cancel'));
      await t.pumpAndSettle();
      expect(find.byType(VideoImport), findsNothing);
      expect(find.textContaining('b.OSV: The card came loose.'), findsOneWidget);
      await t.tap(find.bySemanticsLabel('Close this message'));
      await t.pump();
    }
  });

  testWidgets('Stop leaves the choice in the window of the clip that was stopped, and in no other', (t) async {
    final s = await start(t);
    s.imports.add(clipsOf('ab'));
    e.emit({'event': 'import_video', 'state': 'running', 'done': 3, 'total': 100});
    await open(t, s, 'E:/c/a.OSV');
    e
      ..emit({'event': 'import_video', 'state': 'done', 'folder': 'C:/lib/a'})
      ..emit({'event': 'import_video', 'state': 'running', 'done': 3, 'total': 100});
    await t.pump();
    expect(inWindow(find.textContaining('Clip 2 of 2')), findsOneWidget);
    await t.tap(inWindow(find.text('Stop')));
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pumpAndSettle();
    // The first one is done, and would be offered again.
    expect(find.byType(VideoImport), findsNothing);

    await open(t, s, 'E:/c/c.OSV');
    await t.tap(go);
    await t.pump();
    await t.tap(inWindow(find.text('Stop')));
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pumpAndSettle();
    expect(go, findsOneWidget);
  });

  testWidgets('a folder that could not be asked about does not spoil the next choice', (t) async {
    final s = await start(t);
    await open(t, s, r'C:\v\clip.mp4');
    void choose(String to) => t.widget<WhereTo>(find.byType(WhereTo)).onChanged(to);
    e.fail = 'The drive is gone.';
    choose('X:/gone');
    await t.pump();
    expect(inWindow(find.text('The drive is gone.')), findsOneWidget);
    expect(go, findsNothing);
    choose('D:/there');
    await t.pump();
    expect(find.text('The drive is gone.'), findsNothing);
    expect(go, findsOneWidget);
  });

  testWidgets('removing a project says where its photos stay and how much that is', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'name': 'Night one', 'thumb': 'nowhere.jpg', 'strip': <String>[], 'folder': r'C:\lib\photos\20260402\Camera01'},
    ];
    await start(t);
    expect(find.bySemanticsLabel('Show the photos'), findsOneWidget);
    await t.tap(find.bySemanticsLabel('Remove project'));
    await t.pumpAndSettle();
    expect(find.textContaining(r'C:\lib\photos\20260402\Camera01'), findsOneWidget);
    expect(find.textContaining('1.5 GB'), findsOneWidget);
  });

  testWidgets('the window for a card names the real folder of the library', (t) async {
    final s = await start(t);
    unawaited(showDialog<void>(context: t.element(find.byType(Home)), builder: (_) => BringDialog(s, FakeEngine.set(card: true))));
    await t.pumpAndSettle();
    expect(find.text('The app\'s library'), findsNothing);
    expect(find.textContaining(libraryFolder()), findsOneWidget);
  });

  testWidgets('About tells the version, and leads to help and to the licences', (t) async {
    for (final phone in [false, true]) {
      onPhone = phone;
      await start(t, size: phone ? const Size(360, 640) : const Size(1480, 940));
      await t.tap(find.byTooltip('About'));
      await t.pumpAndSettle();
      expect(find.textContaining(RegExp(r'^Version \d+\.\d+')), findsOneWidget);
      for (final what in ['Licences', 'Report a problem', 'Newer versions', 'Copy details']) {
        expect(find.text(what), findsOneWidget, reason: what);
      }
      expect(find.textContaining('A card'), findsOneWidget, reason: 'the graphics card');
      expect(t.takeException(), isNull);
      await t.tap(find.text('Licences'));
      await t.pump();
      await t.pump(const Duration(seconds: 1));
      expect(find.byType(LicensePage), findsOneWidget);
      await t.pumpWidget(const SizedBox());
    }
  });
}
