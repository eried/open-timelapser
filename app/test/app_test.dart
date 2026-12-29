import 'dart:io';
import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart' show copying;
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/export_sheet.dart';
import 'package:opentimelapser/gap_explorer.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/histogram.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/manager.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/session.dart' show num_;
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/timeline.dart';
import 'package:opentimelapser/timing_editor.dart' show NumberField;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> start(WidgetTester t, {Size size = const Size(1480, 940), bool open = true}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    if (open) {
      e.call('open', {'set': 'a'});
      await t.pump();
      await t.pump(const Duration(seconds: 1));
    }
    e.calls.clear();
  }

  Future<void> panel(WidgetTester t, PanelKind k) async {
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
    await t.pump(const Duration(milliseconds: 300));
  }

  testWidgets('lists what it finds and opens it', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set(card: true)],
    });
    await t.pump();
    expect(find.text('1 new timelapse found'), findsOneWidget);
    expect(find.textContaining('100 photos over 16 min, one every 10 s'), findsOneWidget);
    expect(find.textContaining('1.5 GB on the card'), findsOneWidget);
    await t.tap(find.text('2 April 2026, 22:31'));
    await t.pumpAndSettle();
    // A card asks how: copy is first, and moving says what it does.
    expect(find.text('Bring in 100 photos, 1.5 GB'), findsOneWidget);
    await t.tap(find.text('Move to this computer'));
    await t.pump();
    expect(find.textContaining('then removes it from the card'), findsOneWidget);
    await t.tap(find.text('Move and open'));
    await t.pumpAndSettle();
    expect(e.made('open').single, {'op': 'open', 'set': 'a', 'copy': true, 'move': true});
    expect(find.byType(TimelineView), findsOneWidget);
  });

  testWidgets('says that the first photo is on its way, until it is there', (t) async {
    e.draws = false;
    await start(t);
    expect(find.text('Loading the first photo'), findsOneWidget);
    e.now = const Status(duration: 3.3, photo: 10, fov: 80, drawn: 1);
    e.emit({'event': 'edited'});
    await t.pump(const Duration(milliseconds: 100));
    await t.pump(const Duration(milliseconds: 100));
    expect(find.text('Loading the first photo'), findsNothing);
  });

  testWidgets('flat photos get their own shape and no 360 controls', (t) async {
    e.photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0};
    e.edit['view'] = {...e.edit['view'] as Json, 'aspect': 1.5, 'fov': 74.0, 'pitch': 0.0};
    e.edit['fx'] = {...e.edit['fx'] as Json, 'star_trails': 40};
    await start(t);
    await t.tap(find.byTooltip('Shape of the video'));
    await t.pumpAndSettle();
    expect(find.text('As shot'), findsNWidgets(2));
    expect(find.text('Tiny planet'), findsNothing);
    await t.tap(find.text('16:9'));
    await t.pumpAndSettle();
    expect((e.made('edit').last['patch'] as Json)['view'], {'projection': 'flat', 'aspect': 16 / 9});

    await t.tap(find.byTooltip('Shape of the video'));
    await t.pumpAndSettle();
    await t.tap(find.text('As shot'));
    await t.pumpAndSettle();

    await panel(t, PanelKind.steady);
    expect(find.text('All but the top'), findsOneWidget);
    expect(find.text('Car or tripod'), findsNothing);
    expect(find.text('Level the horizon'), findsNothing);

    await panel(t, PanelKind.effects);
    await t.scrollUntilVisible(find.text('The sky ends'), 200, scrollable: find.byType(Scrollable).last);
    expect(find.text('The sky ends'), findsOneWidget);

    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    expect(find.text('Also the raw 360 video'), findsNothing);
    await t.tap(find.text('Export video'));
    await t.pump();
    final one = (e.made('export').single['presets'] as List).single as Json;
    expect(one['name'], 'video');
    expect(num_(one['w']) / num_(one['h']), closeTo(1.5, 0.01));
  });

  testWidgets('a video becomes photos: how many to keep, progress, stop', (t) async {
    await start(t, open: false);
    expect(find.text('Open a video'), findsOneWidget);
    final s = t.widget<Home>(find.byType(Home)).session;
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'C:\v\clip.mp4'));
    await t.pumpAndSettle();
    expect(find.textContaining('300 pictures, 10 s'), findsOneWidget);
    await t.tap(find.text('1 in 10'));
    await t.pump();
    expect(find.text('Makes 30 photos.'), findsOneWidget);
    await t.tap(find.text('Import and convert'));
    await t.pump();
    expect(e.made('import_video').single, {'op': 'import_video', 'path': r'C:\v\clip.mp4', 'every': 10});
    e.emit({'event': 'import_video', 'state': 'running', 'done': 30, 'total': 300});
    await t.pump();
    expect(find.text('Reading the video, 30 of 300'), findsOneWidget);
    await t.tap(find.text('Stop'));
    await t.pump();
    expect(e.made('import_video_stop'), isNotEmpty);
    e.emit({'event': 'import_video', 'state': 'cancelled'});
    await t.pump();
    expect(find.text('Import and convert'), findsOneWidget);
    await t.tap(find.text('Import and convert'));
    await t.pump();
    e.emit({'event': 'import_video', 'state': 'done', 'folder': r'C:\lib\clip'});
    await t.pumpAndSettle();
    expect(find.byType(VideoImport), findsNothing);
  });

  testWidgets('osv clips are listed and open the import', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': <Map<String, dynamic>>[],
      'clips': [
        {
          'path': r'E:\DCIM\CAM_001\CAM_20260924220639_0012_D.OSV',
          'name': 'CAM_20260924220639_0012_D.OSV',
          'frames': 1674,
          'interval_s': 5.0,
          'start': '2026-09-24 22:06',
          'thumb': 'nowhere.jpg',
        },
      ],
    });
    await t.pump();
    expect(find.text('Camera clips'), findsOneWidget);
    expect(find.textContaining('1,674 photos, one every 5 s'), findsOneWidget);
    await t.tap(find.widgetWithText(OutlinedButton, 'Import and convert'));
    await t.pumpAndSettle();
    expect(find.text('Osmo clip to 360 photos'), findsOneWidget);
    expect(find.textContaining('1,674 photos, one every 5 s, from 24 September 2026, 22:06'), findsOneWidget);
    // Every photo of a camera clip is a timelapse photo, so all are kept unless asked.
    expect(find.text('Makes 1,674 photos.'), findsOneWidget);
    await t.tap(find.widgetWithText(FilledButton, 'Import and convert'));
    await t.pump();
    expect(e.made('import_video').single, {'op': 'import_video', 'path': r'E:\DCIM\CAM_001\CAM_20260924220639_0012_D.OSV', 'every': 1});
    e.emit({'event': 'import_video', 'state': 'running', 'done': 30, 'total': 1674});
    await t.pump();
    expect(find.text('Joining the two lenses, 30 of 1674'), findsOneWidget);
  });

  testWidgets('the clips stay listed after one is imported', (t) async {
    await start(t, open: false);
    final clip = {
      'path': r'E:\DCIM\CAM_001\CAM_20260924220639_0012_D.OSV',
      'name': 'CAM_20260924220639_0012_D.OSV',
      'frames': 1674,
      'interval_s': 5.0,
      'start': '2026-09-24 22:06',
      'thumb': 'nowhere.jpg',
    };
    e.emit({
      'event': 'sets',
      'sets': <Map<String, dynamic>>[],
      'clips': [clip],
    });
    await t.pump();
    // The engine lists the new photos alone after an import, saying nothing of clips.
    e.emit({'event': 'sets', 'sets': <Map<String, dynamic>>[]});
    await t.pump();
    expect(find.textContaining('1,674 photos, one every 5 s'), findsOneWidget);
  });

  testWidgets('recordings the camera could not finish are told of', (t) async {
    await start(t, open: false);
    void found(int n) => e.emit({'event': 'sets', 'sets': <Map<String, dynamic>>[], 'clips': <Map<String, dynamic>>[], 'cut_off': n});
    found(1);
    await t.pump();
    expect(find.text('1 clip can\'t be read: the recording was cut short.'), findsOneWidget);
    found(3);
    await t.pump();
    expect(find.text('3 clips can\'t be read: the recordings were cut short.'), findsOneWidget);
    found(0);
    await t.pump();
    expect(find.text('Camera clips'), findsNothing);
  });

  testWidgets('a video Windows lacks the part for leads to the Store', (t) async {
    await start(t, open: false);
    final s = t.widget<Home>(find.byType(Home)).session;
    e.noVideo = 'Windows needs the HEVC Video Extensions from the Microsoft Store to read this video.';
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'C:\v\clip.mp4'));
    await t.pumpAndSettle();
    expect(find.text(e.noVideo!), findsOneWidget);
    expect(find.text('Open the Store'), findsOneWidget);
    expect(find.text('Import and convert'), findsNothing);
    Navigator.of(t.element(find.byType(VideoImport))).pop();
    await t.pumpAndSettle();
    e.noVideo = 'nowhere.mp4 could not be opened as a video.';
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'C:\v\clip.mp4'));
    await t.pumpAndSettle();
    expect(find.text('Open the Store'), findsNothing);
  });

  testWidgets('the wait for a phone\'s own copy of a video is told of', (t) async {
    await start(t, open: false);
    expect(find.text('Copying the video'), findsNothing);
    copying.value = true;
    await t.pump();
    expect(find.text('Copying the video'), findsOneWidget);
    copying.value = false;
    await t.pump();
    expect(find.text('Copying the video'), findsNothing);
  });

  testWidgets('a clip of one photo says so', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': <Map<String, dynamic>>[],
      'clips': [
        {'path': r'E:\c\one.OSV', 'name': 'one.OSV', 'frames': 1, 'interval_s': 20.0, 'start': '2026-09-24 21:59', 'thumb': 'nowhere.jpg'},
      ],
    });
    await t.pump();
    expect(find.text('1 photo. one.OSV'), findsOneWidget);
  });

  testWidgets('too few photos: said before starting, and it cannot start', (t) async {
    await start(t, open: false);
    final s = t.widget<Home>(find.byType(Home)).session;
    FilledButton go() => t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Import and convert'));
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'E:\c\short.OSV'));
    await t.pumpAndSettle();
    expect(find.text('Makes 12 photos.'), findsOneWidget);
    expect(go().onPressed, isNotNull);
    await t.tap(find.text('1 in 10'));
    await t.pump();
    expect(find.text('Makes only 2 photos; a timelapse needs at least 3.'), findsOneWidget);
    expect(go().onPressed, isNull);
    await t.tap(find.text('1 in 30'));
    await t.pump();
    expect(find.text('Makes only 1 photo; a timelapse needs at least 3.'), findsOneWidget);
    // Its file date was lost in copying, so the time between photos is a guess, and says so.
    expect(find.textContaining('about 5 s apart'), findsOneWidget);
  });

  test('the library of the Store version is outside AppData, which goes when it is uninstalled', () {
    const e = {'LOCALAPPDATA': r'C:\Users\a\AppData\Local', 'USERPROFILE': r'C:\Users\a'};
    // The tests also run where folders are parted by other slashes.
    String at(Map<String, String> e, bool mac, [bool store = false]) => libraryFolder(e, store, mac).replaceAll(r'\', '/');
    expect(at(e, false), 'C:/Users/a/AppData/Local/OpenTimelapser');
    expect(at(e, false, true), 'C:/Users/a/Open Timelapser');
    expect(at({...e, 'OTL_LIBRARY': r'D:\lib'}, false, true), 'D:/lib');
    expect(at({'HOME': '/home/a'}, false), '/home/a/.local/share/OpenTimelapser');
    expect(at({'HOME': '/home/a', 'XDG_DATA_HOME': '/data'}, false), '/data/OpenTimelapser');
    expect(at({'HOME': '/Users/a'}, true), '/Users/a/Library/Application Support/OpenTimelapser');
    // The tests do not run from the Store.
    expect(fromStore(), isFalse);
  });

  testWidgets('without FFmpeg it says how to get it, and exports wait', (t) async {
    await start(t);
    final s = t.widget<Editor>(find.byType(Editor)).session;
    e.media = {'ready': false, 'install': 'sudo apt install ffmpeg'};
    unawaited(showDialog<void>(context: t.element(find.byType(Editor)), builder: (_) => ExportSheet(s)));
    await t.pumpAndSettle();
    expect(find.text('Saving and opening videos needs FFmpeg'), findsOneWidget);
    expect(find.text('sudo apt install ffmpeg'), findsOneWidget);
    FilledButton go() => t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Export video'));
    expect(go().onPressed, isNull);
    await t.tap(find.text('Check again'));
    await t.pumpAndSettle();
    expect(find.text('FFmpeg is still missing'), findsOneWidget);
    e.media = {'ready': true, 'install': null};
    await t.tap(find.text('Check again'));
    await t.pumpAndSettle();
    expect(find.text('sudo apt install ffmpeg'), findsNothing);
    expect(go().onPressed, isNotNull);
  });

  testWidgets('import shows the space needed', (t) async {
    await start(t, open: false);
    final s = t.widget<Home>(find.byType(Home)).session;
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'E:\c\CAM_20260924220639_0012_D.OSV'));
    await t.pumpAndSettle();
    // 1,674 photos of 10.5 MB, with 5 GB free: too little room, said in the warning colour.
    final need = find.text('Needs about 17.6 GB, 5.0 GB free.');
    expect(need, findsOneWidget);
    expect(t.widget<Text>(need).style?.color, Tone.brake);
    await t.tap(find.text('1 in 10'));
    await t.pump();
    expect(find.text('Needs about 1.8 GB, 5.0 GB free.'), findsOneWidget);
    expect(t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Import and convert')).onPressed, isNotNull);
    Navigator.of(t.element(find.byType(VideoImport))).pop();
    await t.pumpAndSettle();
    // An ordinary video: 3840 x 1920 photos at about 0.35 bytes a pixel.
    unawaited(VideoImport.show(t.element(find.byType(Home)), s, r'C:\v\clip.mp4'));
    await t.pumpAndSettle();
    expect(find.text('Needs about 0.2 GB, 50.0 GB free.'), findsOneWidget);
  });

  testWidgets('a card can be opened where it is', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set(card: true)],
    });
    await t.pump();
    await t.tap(find.text('2 April 2026, 22:31'));
    await t.pumpAndSettle();
    await t.tap(find.text('Open from the card'));
    await t.pump();
    expect(find.text('Where to'), findsNothing);
    await t.tap(find.widgetWithText(FilledButton, 'Open'));
    await t.pumpAndSettle();
    expect(e.made('open').single, {'op': 'open', 'set': 'a', 'copy': false});
  });

  testWidgets('a timelapse opened before shows under Recent only', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'name': 'Night one', 'thumb': 'nowhere.jpg', 'strip': <String>[]},
    ];
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set(card: true)],
    });
    await t.pump();
    expect(find.text('Nothing new here'), findsOneWidget);
    expect(find.text('One you opened before is under Recent.'), findsOneWidget);
    expect(find.text('Night one'), findsOneWidget);
    expect(find.textContaining('on the card'), findsNothing);
  });

  testWidgets('an empty folder says what to try', (t) async {
    await start(t, open: false);
    e.emit({'event': 'sets', 'sets': <dynamic>[]});
    await t.pump();
    expect(find.text('No timelapses here'), findsOneWidget);
  });

  testWidgets('photos panel counts, without repeating the photos', (t) async {
    await start(t);
    expect(find.text('2 to review'), findsOneWidget);
    expect(find.text('1 left out'), findsOneWidget);
    expect(find.text('Brighter than its neighbours by 30%'), findsNothing);
    await t.tap(find.text('Keep all'));
    expect(e.edit['decisions'], {'20': true, '40': true});
  });

  testWidgets('X leaves out the photo under the playhead', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    expect(e.edit['decisions'], {'10': false});
  });

  testWidgets('keys play, record and undo', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.made('play').single['on'], true);
    await t.sendKeyEvent(LogicalKeyboardKey.keyR);
    expect(e.made('record').single['on'], true);
    await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await t.sendKeyEvent(LogicalKeyboardKey.keyZ);
    await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(e.made('undo'), hasLength(1));
  });

  testWidgets('typing a place does not trigger shortcuts', (t) async {
    await start(t);
    await panel(t, PanelKind.overlay);
    await t.tap(find.byType(TextField));
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    await t.enterText(find.byType(TextField), 'Abisko');
    expect((e.edit['fx'] as Map)['place'], 'Abisko');
    expect(e.made('play'), isEmpty);
    expect(e.edit['decisions'], isEmpty);
  });

  testWidgets('dragging the picture turns the view and keeps it as the framing', (t) async {
    await start(t);
    await t.drag(find.byType(Preview), const Offset(-100, 0), touchSlopX: 0);
    final look = e.made('look').lastWhere((c) => c['yaw'] != null);
    expect(look['yaw'] as double, greaterThan(5));
    expect((look['pitch'] as double), closeTo(0, 0.5));
    expect((e.edit['view'] as Map)['yaw'], look['yaw']);
  });

  testWidgets('looking around during a move offers to keep it, and does not change the view', (t) async {
    (e.edit['takes'] as List).add({'id': 1, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await t.drag(find.byType(Preview), const Offset(-100, 0), touchSlopX: 0);
    await t.pump(const Duration(milliseconds: 50));
    await t.pump(const Duration(milliseconds: 50));
    expect((e.edit['view'] as Map)['yaw'], 0.0);
    expect(find.text('Cancel'), findsOneWidget);
    await t.tap(find.text('Add keyframe'));
    expect(e.made('key_here'), hasLength(1));
  });

  testWidgets('a 360 view goes on over the top, a flat photo does not', (t) async {
    double most() => [for (final l in e.made('look')) if (l['pitch'] != null) num_(l['pitch'])].reduce((a, b) => a > b ? a : b);
    e.now = const Status(duration: 3.3, photo: 10, pitch: 80, fov: 80);
    await start(t);
    await t.drag(find.byType(Preview), const Offset(0, 300), touchSlopY: 0);
    expect(most(), greaterThan(95));
    // A still view keeps the same place, told the short way.
    e.now = const Status(duration: 3.3, photo: 10, pitch: 200, fov: 80);
    await t.drag(find.byType(Preview), const Offset(0, 5), touchSlopY: 0);
    expect(num_((e.edit['view'] as Map)['pitch']), closeTo(-160, 1));

    await t.pumpWidget(const SizedBox());
    e = FakeEngine()
      ..photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0}
      ..now = const Status(duration: 3.3, photo: 10, pitch: 80, fov: 80);
    await start(t);
    await t.drag(find.byType(Preview), const Offset(0, 300), touchSlopY: 0);
    expect(most(), lessThanOrEqualTo(90));
  });

  testWidgets('a recorded move can be aimed, zoomed and made keyframes', (t) async {
    (e.edit['takes'] as List).add({'id': 1, 'name': 'Aurora', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await panel(t, PanelKind.move);
    await t.tap(find.text('Aurora'));
    await t.pump();
    expect(find.text('Turn it sideways'), findsOneWidget);
    expect(find.text('How much it moves'), findsOneWidget);
    await t.ensureVisible(find.text('Make it keyframes'));
    await t.pump();
    await t.tap(find.text('Make it keyframes'));
    expect(e.made('take_to_keys').single['id'], 1);
  });

  testWidgets('a look-around during a move is dropped when playing starts', (t) async {
    (e.edit['takes'] as List).add({'id': 1, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await t.drag(find.byType(Preview), const Offset(-100, 0), touchSlopX: 0);
    await t.pump(const Duration(milliseconds: 50));
    e.calls.clear();
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.calls.map((c) => c['op']).toList(), containsAllInOrder(['look', 'play']));
    expect(e.made('look').first['cam'], isNull);
  });

  testWidgets('Record lives in the Camera panel, and R opens it', (t) async {
    await start(t);
    expect(find.text('Record'), findsNothing);
    await t.sendKeyEvent(LogicalKeyboardKey.keyR);
    await t.pump(const Duration(milliseconds: 300));
    expect(e.made('record').single['on'], true);
    expect(find.text('Record'), findsOneWidget);
    expect(find.byTooltip('Record how you move the view (R)'), findsOneWidget);
  });

  testWidgets('photo sections open the manager on their photos', (t) async {
    await start(t);
    await t.tap(find.text('2 to review'));
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('Photo manager'), findsNWidgets(2));
    // Already showing those: the count is no longer a button.
    expect(find.ancestor(of: find.text('2 to review'), matching: find.byWidgetPredicate((w) => w is InkWell && w.onTap == null)), findsOneWidget);
    expect(find.textContaining('These stay in until you decide. Click one to see it'), findsOneWidget);
  });

  testWidgets('steady can show its correction on the picture', (t) async {
    await start(t);
    await panel(t, PanelKind.steady);
    expect(find.byWidgetPredicate((w) => w is CustomPaint && w.painter is SteadyTrail), findsNothing);
    await t.tap(find.text('Show the correction on the picture'));
    await t.pump();
    expect(find.byWidgetPredicate((w) => w is CustomPaint && w.painter is SteadyTrail), findsOneWidget);
  });

  testWidgets('a press on the correction ring shows its switch, a drag still turns the view', (t) async {
    await start(t);
    await panel(t, PanelKind.steady);
    await t.tap(find.text('Show the correction on the picture'));
    await panel(t, PanelKind.look);
    final ring = t.getCenter(find.bySemanticsLabel('Settings of the correction'));
    await t.tapAt(ring + const Offset(60, 0));
    await t.pumpAndSettle();
    expect(find.text('Show the correction on the picture'), findsNothing);
    e.calls.clear();
    await t.dragFrom(ring, const Offset(80, 0));
    await t.pumpAndSettle();
    expect(e.made('look'), isNotEmpty);
    expect(find.text('Show the correction on the picture'), findsNothing);
    await t.tapAt(ring);
    await t.pumpAndSettle();
    await t.tap(find.text('Show the correction on the picture'));
    await t.pump();
    expect(find.bySemanticsLabel('Settings of the correction'), findsNothing);
  });

  testWidgets('the speed follows the song, and every step of it can be tuned', (t) async {
    e.edit['music'] = {
      ...e.edit['music'] as Json,
      'path': '/music/song.oga',
      'beats': [for (var i = 0; i < 40; i++) i * 0.5],
      'loud': [for (var i = 0; i < 200; i++) (i % 10) / 10],
      'wave': [for (var i = 0; i < 400; i++) (i % 10) / 10],
    };
    await start(t);
    await panel(t, PanelKind.speed);
    Json music() => e.edit['music'] as Json;
    Future<void> press(Finder f) async {
      await Scrollable.ensureVisible(t.element(f), alignment: 0.4);
      await t.pump();
      await t.tap(f);
      await t.pump();
    }

    expect(find.text('song.oga'), findsOneWidget);
    // Only those under the video, which is 3.3 seconds long.
    expect(find.text('7 hits in this part of the song'), findsOneWidget);
    await press(find.text('Apply to the speed'));
    expect(e.made('apply_song'), hasLength(1));
    await press(find.text('Keep it up to date'));
    expect(music()['follow'], true);
    Future<void> pick(String combo, String item) async {
      await press(find.byTooltip(combo));
      await t.pumpAndSettle();
      await t.ensureVisible(find.text(item).last);
      await t.pumpAndSettle();
      await t.tap(find.text(item).last);
      await t.pumpAndSettle();
    }

    Json beat() => music()['beat'] as Json;
    expect(find.byTooltip('The beat it begins on'), findsNothing);
    await pick('Which beats count', 'Every 4th');
    await pick('The beat it begins on', 'From beat 3');
    expect((beat()['every'], beat()['first']), (4, 2));
    for (final name in const ['Pulse', 'Switch', 'Stairs', 'Build up', 'Wave', 'Stop', 'Loudness', 'Pace of the beats', 'Rush']) {
      await pick('What happens on the beat', name);
      expect(find.textContaining(RegExp('^(Speed |First speed|Second speed)')), findsNWidgets(3), reason: name);
      expect(t.takeException(), isNull, reason: name);
    }
    expect(beat()['mode'], 'rush');
    Future<void> type(String dial, String shown, String n) async {
      await press(find.descendant(of: find.widgetWithText(Dial, dial), matching: find.text(shown)));
      await t.pumpAndSettle();
      await t.enterText(find.byType(EditableText).last, n);
      await t.tap(find.text('Set'));
      await t.pumpAndSettle();
    }

    await type('Speed between beats', '0.50x', '8');
    expect(num_(beat()['slow']), closeTo(8, 0.01));
    expect(num_(beat()['fast']), 5, reason: 'the two are free of each other');
    expect(find.text('Slows down in'), findsOneWidget);
    await press(find.text('Swap the two'));
    expect((num_(beat()['slow']), num_(beat()['fast']).round()), (5, 8));
    expect(find.text('Speeds up in'), findsOneWidget);
    await type('Speed on the beat', '8.00x', '35');
    expect(num_(beat()['fast']), closeTo(35, 0.05));
    await type('Way back, of the time to the next beat', '70%', '150');
    expect(beat()['burst'], 1.5);
    await pick('Settings to start from', 'Spikes');
    expect((beat()['slow'], beat()['fast'], beat()['hold'], beat()['strength']), (1.0, 20.0, 0.13, 0.0));

    Json find_() => music()['find'] as Json;
    await pick('Which sounds are listened to', 'Kick drum, 30 Hz to 100 Hz');
    expect(find_()['range'], [30.0, 100.0]);
    // One's own frequencies, typed.
    await pick('Which sounds are listened to', 'My own frequencies');
    await pick('The highest frequency', 'Another frequency');
    await t.enterText(find.byType(EditableText).last, '950');
    await t.tap(find.text('Set'));
    await t.pumpAndSettle();
    expect(find_()['range'], [30.0, 950.0]);
    expect(find.text('To 950 Hz'), findsOneWidget);
    await pick('How beats are found', 'Even beat');
    expect(find.text('7 beats in this part of the song, 120 a minute'), findsOneWidget);
    // One's own tempo, in beats a minute or in hertz.
    await pick('How beats are found', 'My own tempo');
    await pick('Beats a second, in hertz', '1.5 Hz');
    expect((find_()['hits'], find_()['own']), (false, 90.0));
    expect(find.text('90 a minute'), findsOneWidget);
    await pick('How beats are found', 'Every hit');
    await pick('Seconds between two hits at least', '0.50 s apart');
    expect((find_()['hits'], find_()['own'], find_()['apart']), (true, 0, 0.5));
    // Dragging the song to the left starts it later.
    await Scrollable.ensureVisible(t.element(find.byType(SongStrip)), alignment: 0.4);
    await t.pump();
    await t.drag(find.byType(SongStrip), const Offset(-100, 0));
    await t.pump();
    expect(num_(music()['offset']), greaterThan(0.5));
    expect(t.takeException(), isNull);
  });

  testWidgets('only Custom shows the steps of the light, right under the choice', (t) async {
    await start(t);
    await panel(t, PanelKind.light);
    expect(find.text('One level'), findsNothing);
    expect(find.text('How it works'), findsNothing);
    await t.tap(find.text('Custom'));
    await t.pump();
    expect((e.edit['light'] as Map)['preset'], 'custom');
    expect(t.getTopLeft(find.text('Measured band')).dy, lessThan(t.getTopLeft(find.text('Strength')).dy));
    await t.ensureVisible(find.text('One level'));
    await t.pump();
    await t.tap(find.text('One level'));
    await t.pump();
    final l = e.edit['light'] as Map;
    expect((l['custom'] as Map)['trend'], 'level');
    expect((l['custom'] as Map)['window'], 4);
  });

  testWidgets('the playback speed is a button that opens its slider', (t) async {
    await start(t);
    expect(find.byType(RateSlider), findsNothing);
    await t.tap(find.byTooltip('Playback speed'));
    await t.pump();
    await t.tapAt(t.getRect(find.byType(RateSlider)).centerRight - const Offset(11, 0));
    expect(e.made('rate').last.values.whereType<num>().last, greaterThan(3));
    await t.tap(find.byTooltip('Playback speed'));
    await t.pump();
    expect(find.byType(RateSlider), findsNothing);
  });

  test('the correction never reads minus zero', () {
    expect(SteadyTrail.deg(-0.001), '0.00°');
    expect(SteadyTrail.deg(-1.236), '-1.24°');
  });

  testWidgets('timing lane name opens exact values; each point has its own curve', (t) async {
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 10.0, 'speed': 1.0},
        {'f': 60.0, 'speed': 4.0},
      ],
    };
    await start(t);
    // The lane's name opens its panel, and the table is one press away.
    await t.tap(find.text('Timing').last);
    await t.pumpAndSettle();
    await t.ensureVisible(find.text('Edit the points'));
    await t.tap(find.text('Edit the points'));
    await t.pumpAndSettle();
    expect(find.text('To the next point'), findsOneWidget);
    // Photo numbers count from 1.
    expect(find.widgetWithText(TextField, '11'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, '4.00'), '2.5');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pump();
    expect(((e.edit['speed'] as Map)['points'] as List)[1]['speed'], 2.5);
    await t.tap(find.text('Lane default'));
    await t.pumpAndSettle();
    await t.tap(find.text('Stay, then jump').last);
    await t.pumpAndSettle();
    expect(((e.edit['speed'] as Map)['points'] as List)[0]['ease'], 'hold');
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
  });

  testWidgets('exact keyframes, by way of the lane name', (t) async {
    e.edit['keys'] = [
      {'f': 10.0, 'yaw': 5.0, 'pitch': 0.0, 'roll': 0.0, 'zoom': 1.0, 'warmth': 0.0},
      {'f': 50.0, 'yaw': -20.0, 'pitch': 3.0, 'roll': 0.0, 'zoom': 0.0, 'warmth': 0.0},
    ];
    await start(t);
    await t.tap(find.text('Framing').last);
    await t.pumpAndSettle();
    await t.ensureVisible(find.text('Edit all'));
    await t.tap(find.text('Edit all'));
    await t.pumpAndSettle();
    expect(find.text('Framing keyframes'), findsOneWidget);
    expect(find.widgetWithText(TextField, '2.00'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, '-20.0'), '-35');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pump();
    expect((e.edit['keys'] as List)[1]['yaw'], -35);
    await t.tap(find.text('Smooth curve'));
    await t.pumpAndSettle();
    await t.tap(find.text('Stay, then jump').last);
    await t.pumpAndSettle();
    expect((e.edit['keys'] as List)[0]['ease'], 'hold');
  });

  testWidgets('lane editors fit a phone', (t) async {
    e.edit['keys'] = [
      {'f': 10.0, 'yaw': 5.0, 'pitch': 0.0, 'roll': 0.0, 'zoom': 1.0, 'warmth': 0.0},
      {'f': 50.0, 'yaw': -20.0, 'pitch': 3.0, 'roll': 0.0, 'zoom': 0.0, 'warmth': 0.0},
    ];
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 10.0, 'speed': 1.0},
        {'f': 60.0, 'speed': 4.0},
      ],
    };
    await start(t, size: const Size(412, 915));
    for (final (lane, edit) in [('Framing', 'Edit all'), ('Timing', 'Edit the points')]) {
      await t.tap(find.text(lane).last);
      await t.pumpAndSettle();
      await Scrollable.ensureVisible(t.element(find.text(edit)), alignment: 0.5);
      await t.pumpAndSettle();
      await t.tap(find.text(edit));
      await t.pumpAndSettle();
      expect(t.takeException(), isNull, reason: lane);
      await t.tap(find.text('Done'));
      await t.pumpAndSettle();
    }
  });

  testWidgets('plus and minus zoom the view', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.equal);
    await t.sendKeyEvent(LogicalKeyboardKey.minus);
    final fovs = [
      for (final l in e.made('look'))
        if (l['fov'] != null) num_(l['fov']),
    ];
    expect(fovs.first, closeTo(64, 0.01));
    expect(num_((e.edit['view'] as Map)['fov']), closeTo(80, 0.01));
  });

  testWidgets('colour shows the histogram and Auto sets the sliders in one step', (t) async {
    await start(t);
    await panel(t, PanelKind.look);
    await t.pump(const Duration(milliseconds: 50));
    expect(e.made('colours'), isNotEmpty);
    expect(find.byType(ColourHistogram), findsOneWidget);
    expect(find.text('Pure black 4.0%'), findsOneWidget);
    expect(find.text('Pure white none'), findsOneWidget);
    // New colours ask for the histogram again.
    final asked = e.made('colours').length;
    await t.tap(find.text('Auto'));
    await t.pump();
    expect(e.made('auto_look'), hasLength(1));
    expect(num_((e.edit['look'] as Map)['exposure']), closeTo(1.2, 1e-9));
    expect(num_((e.edit['look'] as Map)['warmth']), closeTo(0.2, 1e-9));
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('+1.2 stops'), findsOneWidget);
    // Auto now shows as the chosen look.
    expect(find.descendant(of: find.byType(Choice<String>), matching: find.text('Auto')), findsOneWidget);
    expect(e.made('colours').length, greaterThan(asked));
  });

  testWidgets('a connected controller shows its guide', (t) async {
    await start(t);
    await panel(t, PanelKind.move);
    expect(find.text('Press Record and drag the picture while it plays, or use a game controller.'), findsOneWidget);
    e.emit({'event': 'pad', 'name': 'Xbox Controller'});
    await t.pump();
    expect(find.text('Press Record and drag the picture while it plays, or use the Xbox Controller.'), findsOneWidget);
    expect(find.byWidgetPredicate((w) => w is Tooltip && (w.message ?? '').contains('A: Record or stop')), findsWidgets);
    expect(find.byIcon(Icons.sports_esports), findsOneWidget);
    e.emit({'event': 'pad', 'name': null});
    await t.pump();
    expect(find.textContaining('Xbox Controller'), findsNothing);
  });

  testWidgets('zoom buttons grey out at their limits', (t) async {
    await start(t);
    bool on(String tip) => t.widget<InkWell>(find.descendant(of: find.bySemanticsLabel(tip), matching: find.byType(InkWell))).onTap != null;
    expect(on('Zoom out'), isFalse);
    expect(on('Show all'), isFalse);
    expect(on('Zoom in'), isTrue);
    for (var i = 0; i < 20; i++) {
      await t.tap(find.bySemanticsLabel('Zoom in'), warnIfMissed: false);
      await t.pump();
    }
    expect(on('Zoom in'), isFalse);
    expect(on('Zoom out'), isTrue);
  });

  testWidgets('compare: B flag, above and below, nothing changed, the badge', (t) async {
    e.edit['align'] = <String, dynamic>{...e.edit['align'] as Map, 'on': false};
    e.edit['light'] = <String, dynamic>{'preset': 'none', 'strength': 1.0};
    await start(t);
    await panel(t, PanelKind.compare);
    await t.tap(find.text('Before and after'));
    await t.pump();
    expect(find.text('Nothing changed yet'), findsOneWidget);
    expect(find.text('Comparing: before and after'), findsOneWidget);
    // A tall video splits above and below.
    expect(e.made('compare').last['how']['down'], true);
    await t.tap(find.text('Side by side'));
    await t.pump();
    expect(e.made('compare').last['how']['down'], false);
    await t.tap(find.byTooltip('Stop comparing'));
    await t.pump();
    expect(e.made('compare').last['how'], {'mode': 'off'});
  });

  testWidgets('photo manager: tick out, pick several, choose a gap', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('Photo manager'), findsNWidgets(2));
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 1,')));
    await t.pump();
    await t.tap(find.text('Leave out'));
    await t.pump();
    expect((e.edit['decisions'] as Map)['0'], false);
    expect(e.made('seek_photo').last['f'], 0.0);
    await t.tap(find.text('To review 2'));
    await t.pump();
    await t.tap(find.text('Pick all'));
    await t.pump();
    await t.tap(find.text('Use'));
    await t.pump();
    expect((e.edit['decisions'] as Map)['20'], true);
    expect((e.edit['decisions'] as Map)['40'], true);
    await t.tap(find.text('Gaps 1'));
    await t.pump();
    expect(find.text('Photos 51 to 52 missing, filled'), findsOneWidget);
    await t.tap(find.text('Skip'));
    await t.pump();
    expect((e.edit['gaps'] as Map)['50'], 'close');
    // It stays open while panels change.
    await panel(t, PanelKind.look);
    expect(find.text('Photo manager'), findsOneWidget);
  });

  testWidgets('missing photos offer AI when the engine has it', (t) async {
    await start(t);
    await t.ensureVisible(find.text('Missing photos'));
    expect(find.text('Auto (Blend)'), findsOneWidget);
    expect(find.text('AI'), findsNothing);
    e.ai = true;
    e.emit({'event': 'edited'});
    await t.pump();
    expect(find.text('Auto (AI)'), findsOneWidget);
    await t.tap(find.text('AI'));
    await t.pump();
    expect(e.edit['gap'], 'ai');
    // Each gap can be AI too.
    await t.tap(find.text('Choose per gap'));
    await t.pumpAndSettle();
    expect(find.text('Photos 51 to 52 missing, filled'), findsOneWidget);
    await t.tap(find.descendant(of: find.byType(PhotoManager), matching: find.text('AI')));
    await t.pump();
    expect((e.edit['gaps'] as Map)['50'], 'ai');
  });

  testWidgets('smooth with AI on picked photos, shown on them, and removed', (t) async {
    e.ai = true;
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 3,')));
    await t.pump();
    await t.sendKeyDownEvent(LogicalKeyboardKey.shift);
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 6,')));
    await t.sendKeyUpEvent(LogicalKeyboardKey.shift);
    await t.pump();
    await t.tap(find.text('Smooth with AI'));
    await t.pumpAndSettle();
    await t.tap(find.text('3 between each two'));
    await t.pumpAndSettle();
    expect(e.edit['smooth'], [
      {'from': 2, 'to': 5, 'per': 3},
    ]);
    expect(find.text('AI 3'), findsNWidgets(4));
    await t.tap(find.text('Smooth with AI'));
    await t.pumpAndSettle();
    await t.tap(find.text('No smoothing'));
    await t.pumpAndSettle();
    expect(e.edit['smooth'], isEmpty);
  });

  test('smoothing ranges are trimmed, split and joined, never lost', () {
    Map<String, int> r(int from, int to, int per) => {'from': from, 'to': to, 'per': per};
    // One photo means between it and the next.
    expect(smoothRanges([], 5, 5, 3), [r(5, 6, 3)]);
    // A new amount inside a range splits it around the new part.
    expect(smoothRanges([r(10, 30, 1)], 15, 15, 3), [r(10, 15, 1), r(15, 16, 3), r(16, 30, 1)]);
    // No smoothing on part of a range keeps the rest.
    expect(smoothRanges([r(10, 30, 1)], 20, 30, 0), [r(10, 20, 1)]);
    expect(smoothRanges([r(10, 30, 1)], 5, 12, 0), [r(12, 30, 1)]);
    // Ranges elsewhere stay as they are.
    expect(smoothRanges([r(1, 3, 7), r(10, 30, 1)], 10, 30, 0), [r(1, 3, 7)]);
  });

  testWidgets('no AI smoothing without the in-betweener', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 3,')));
    await t.pump();
    expect(find.text('Smooth with AI'), findsNothing);
  });

  testWidgets('the gap explorer shows each way and picks one', (t) async {
    e.ai = true;
    await start(t);
    await t.ensureVisible(find.text('Choose per gap'));
    await t.tap(find.text('Choose per gap'));
    await t.pumpAndSettle();
    await t.tap(find.descendant(of: find.byType(PhotoManager), matching: find.text('Compare')));
    await t.pumpAndSettle();
    // In the shape of the video: 9:16 here.
    expect(e.made('gap_look').single, allOf(containsPair('at', 50), containsPair('w', 270), containsPair('h', 480)));
    final x = find.byType(GapExplorer);
    for (final n in ['Blend', 'Motion', 'AI  (in use)']) {
      expect(find.descendant(of: x, matching: find.text(n)), findsOneWidget);
    }
    expect(find.descendant(of: x, matching: find.text('Use this')), findsNWidgets(3));
    // Moving across the gap looks again.
    await t.drag(find.descendant(of: x, matching: find.byType(Slider)), const Offset(80, 0));
    await t.pumpAndSettle();
    expect(e.made('gap_look'), hasLength(2));
    expect(e.made('gap_look').last['k'], greaterThan(0.5));
    await t.tap(find.descendant(of: find.byKey(const ValueKey('pick-ai')), matching: find.text('Use this')));
    await t.pumpAndSettle();
    expect((e.edit['gaps'] as Map)['50'], 'ai');
    expect(x, findsNothing);
  });

  testWidgets('AI progress shows and can be stopped; a failure says what happens', (t) async {
    e.ai = true;
    await start(t);
    await t.ensureVisible(find.text('Missing photos'));
    e.emit({'event': 'ai', 'state': 'running', 'done': 1, 'total': 4});
    await t.pump();
    expect(find.text('Making AI in-betweens, 1 of 4'), findsOneWidget);
    await t.tap(find.text('Stop'));
    await t.pump();
    expect(e.made('ai_stop'), isNotEmpty);
    e
      ..aiWanted = 3
      ..aiStopped = true;
    e.emit({'event': 'ai', 'state': 'idle', 'done': 1});
    await t.pumpAndSettle();
    expect(find.textContaining('Making AI'), findsNothing);
    // Stopped, with a way to carry on.
    expect(find.text('AI in-betweens stopped, 3 left'), findsOneWidget);
    await t.tap(find.text('Resume'));
    await t.pump();
    expect(e.made('ai_resume'), isNotEmpty);
    e
      ..aiWanted = 0
      ..aiStopped = false;
    e.emit({'event': 'ai', 'state': 'idle', 'done': 3});
    await t.pumpAndSettle();
    expect(find.text('Resume'), findsNothing);
    e.emit({'event': 'ai', 'state': 'failed', 'message': 'The graphics card could not run it.', 'detail': 'vkCreateInstance failed -9'});
    await t.pump();
    expect(find.textContaining('AI in-betweens could not be made. The graphics card could not run it. Motion is shown instead.'), findsOneWidget);
    expect(find.textContaining('vkCreateInstance'), findsNothing);
    // The program's own words, for anyone who wants them.
    await t.pump(const Duration(milliseconds: 500));
    await t.tap(find.text('Details'));
    await t.pumpAndSettle();
    expect(find.textContaining('vkCreateInstance failed -9'), findsOneWidget);
  });

  testWidgets('star trails: comet or growing, and which lights trail', (t) async {
    await start(t);
    await panel(t, PanelKind.effects);
    Map fx() => e.edit['fx'] as Map;
    expect(find.text('Length'), findsNothing);
    await t.tap(find.text('Comet'));
    await t.pumpAndSettle();
    expect((fx()['star_trails'], fx()['trail_growing']), (40, false));
    for (final n in ['Length', 'Dimmest light', 'Brightest light', 'Star size', 'Sky only', 'Everywhere', 'Trail brightness', 'Fade in']) {
      expect(find.text(n), findsOneWidget, reason: n);
    }
    expect(find.text('Anything'), findsOneWidget);
    await t.tap(find.text('Growing'));
    await t.pumpAndSettle();
    expect((fx()['star_trails'], fx()['trail_growing']), (40, true));
    expect(find.text('Builds over 40 photos'), findsOneWidget);
    await t.tap(find.descendant(of: find.byKey(const ValueKey('trail-mode')), matching: find.text('Off')));
    await t.pumpAndSettle();
    expect(fx()['star_trails'], 0);
    expect(find.text('Length'), findsNothing);
    await t.tap(find.text('Comet'));
    await t.pumpAndSettle();
    await t.ensureVisible(find.text('Everywhere'));
    await t.tap(find.text('Everywhere'));
    await t.pumpAndSettle();
    expect(fx()['trail_sky'], false);
  });

  testWidgets('mount outline: drawn corner by corner on the preview, looking down', (t) async {
    await start(t);
    await panel(t, PanelKind.effects);
    Map fx() => e.edit['fx'] as Map;
    await Scrollable.ensureVisible(t.element(find.text('Draw the outline')), alignment: 0.3);
    await t.pumpAndSettle();
    await t.tap(find.text('Draw the outline'));
    await t.pumpAndSettle();
    expect(e.calls.where((c) => c['op'] == 'look').last['pitch'], -90);
    final pad = find.byKey(const Key('outliner'));
    expect(pad, findsOneWidget);
    final r = t.getRect(pad);
    for (final p in const [Offset(0.3, 0.5), Offset(0.7, 0.5), Offset(0.5, 0.8)]) {
      await t.tapAt(r.topLeft + Offset(p.dx * r.width, p.dy * r.height));
      await t.pump(const Duration(milliseconds: 400));
    }
    await t.pumpAndSettle();
    final c = fx()['mount_outline'] as List;
    expect(c.length, 3);
    expect((num_(c[0][0]) - (0.3 * 360 - 180)).abs() < 2 && (num_(c[2][1]) - 0.8 * 90).abs() < 2, isTrue, reason: '$c');
    // A corner dragged moves; the undo takes the last one away.
    final first = r.topLeft + Offset(0.3 * r.width, 0.5 * r.height);
    await t.dragFrom(first, const Offset(0, -40));
    await t.pumpAndSettle();
    expect(num_((fx()['mount_outline'] as List)[0][1]) < 0.5 * 90 - 5, isTrue, reason: '${fx()['mount_outline']}');
    await t.tap(find.text('Undo corner'));
    await t.pumpAndSettle();
    expect((fx()['mount_outline'] as List).length, 2);
    await t.tapAt(r.topLeft + Offset(0.5 * r.width, 0.2 * r.height));
    await t.pump(const Duration(milliseconds: 400));
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    expect(pad, findsNothing);
    expect(find.text('Your outline, 3 corners. It sets the size and shape.'), findsOneWidget);
    expect(find.text('Size'), findsNothing, reason: 'the outline sets the size');
    await t.tap(find.text('Remove the outline'));
    await t.pumpAndSettle();
    expect(fx()['mount_outline'], isEmpty);
  });

  testWidgets('own patch over the mount: colour, app logo, none', (t) async {
    (e.edit['fx'] as Map)['patch_below'] = 30.0;
    await start(t);
    await panel(t, PanelKind.effects);
    Map fx() => e.edit['fx'] as Map;
    await Scrollable.ensureVisible(t.element(find.text('Your own')), alignment: 0.3);
    await t.pumpAndSettle();
    await t.tap(find.text('Your own'));
    await t.pumpAndSettle();
    expect(fx()['mount_fill'], 'patch');
    expect(find.text('No picture, just the colour.'), findsOneWidget);
    await Scrollable.ensureVisible(t.element(find.text('White')), alignment: 0.3);
    await t.pumpAndSettle();
    await t.tap(find.text('White'));
    await t.pumpAndSettle();
    expect(fx()['mount_colour'], [0.92, 0.92, 0.92]);
    await t.runAsync(() async {
      await t.tap(find.text('App logo'));
      for (var i = 0; i < 50 && (fx()['mount_picture'] as String).isEmpty; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
      }
    });
    await t.pumpAndSettle();
    final logo = fx()['mount_picture'] as String;
    expect(logo, endsWith('logo.png'));
    expect(File(logo).readAsBytesSync().take(4), [0x89, 0x50, 0x4E, 0x47]);
    expect(find.text('The app logo.'), findsOneWidget);
    await t.tap(find.text('No picture'));
    await t.pumpAndSettle();
    expect(fx()['mount_picture'], '');
  });

  testWidgets('clock: formats, font, handles on the picture', (t) async {
    await start(t);
    await panel(t, PanelKind.overlay);
    await t.ensureVisible(find.text('Clock'));
    await t.tap(find.text('Clock'));
    await t.pump();
    expect((e.edit['fx'] as Map)['clock'], true);
    await t.ensureVisible(find.text('Seconds').first);
    await t.tap(find.text('Seconds').first);
    await t.pump();
    expect((e.edit['fx'] as Map)['clock_detail'], 'seconds');
    await t.ensureVisible(find.text('Write the format'));
    await t.tap(find.text('Write the format'));
    await t.pump();
    expect((e.edit['fx'] as Map)['clock_format'], 'HH:mm:ss\nd MMMM yyyy');
    await Scrollable.ensureVisible(t.element(find.text('Change')), alignment: 0.5);
    await t.pump();
    await t.tap(find.text('Change'));
    await t.pumpAndSettle();
    await t.tap(find.text('Arial'));
    await t.pumpAndSettle();
    expect((e.edit['fx'] as Map)['clock_font'], r'C:\Windows\Fonts\arial.ttf');
    // Drag the clock anywhere: it lands where it is let go, hanging from its right edge on the right.
    final h = find.byTooltip('Drag to move the clock');
    expect(h, findsOneWidget);
    final before = t.getRect(h);
    await t.timedDrag(h, Offset(before.width * 2, -before.height), const Duration(milliseconds: 300));
    await t.pump();
    final xy = ((e.edit['fx'] as Map)['clock_xy'] as List).cast<num>();
    expect(xy[0], greaterThan(0.1));
    // Pull the corner: it grows.
    final size = num_((e.edit['fx'] as Map)['clock_size']);
    await t.timedDrag(find.byTooltip('Drag to resize the clock'), const Offset(40, 10), const Duration(milliseconds: 300));
    await t.pump();
    expect(num_((e.edit['fx'] as Map)['clock_size']), greaterThan(size));
  });

  testWidgets('a take: recorded speed is off and can be switched on', (t) async {
    (e.edit['takes'] as List).add({'id': 7, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await panel(t, PanelKind.move);
    // Folded until pressed, and folded again the same way.
    expect(find.text('Recorded at about 0.50x'), findsNothing);
    await t.tap(find.text('Take 1'));
    await t.pump();
    expect(find.text('Recorded at about 0.50x'), findsOneWidget);
    await t.tap(find.text('Take 1'));
    await t.pump();
    expect(find.text('Recorded at about 0.50x'), findsNothing);
    await t.tap(find.text('Take 1'));
    await t.pump();
    await t.tap(find.text('Use the recorded speed'));
    expect(e.made('take').single, {'op': 'take', 'id': 7, 'use_speed': true});
  });

  testWidgets('overlapping moves: each says how it joins the ones below', (t) async {
    final takes = e.edit['takes'] as List;
    takes.add({'id': 1, 'name': 'Pan', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 0.0, 'to': 90.0, 'speed': 1.0});
    takes.add({'id': 2, 'name': 'Look', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 30.0, 'to': 50.0, 'speed': 1.0, 'join': 'add', 'strength': 1.0});
    await start(t);
    await panel(t, PanelKind.move);
    await t.tap(find.text('Look'));
    await t.pump();
    // Added on top, with its strength.
    expect(find.text('Adds its turning to the moves below, from nothing at its start.'), findsOneWidget);
    expect(find.text('Strength'), findsOneWidget);
    await t.tap(find.text('Mix'));
    expect(e.made('take').single, {'op': 'take', 'id': 2, 'join': 'mix'});
  });

  testWidgets('trim: Reset is an icon on the same line and brings every photo back', (t) async {
    e.edit['section'] = [10, 90];
    await start(t);
    final reset = find.byTooltip('Reset to every photo');
    await t.ensureVisible(reset);
    await t.pump();
    expect((t.getCenter(reset).dy - t.getCenter(find.text('End here')).dy).abs(), lessThan(4));
    await t.tap(reset);
    await t.pump();
    expect(e.edit['section'], [0, FakeEngine.n]);
  });

  testWidgets('a single move has no join choice', (t) async {
    (e.edit['takes'] as List).add({'id': 1, 'name': 'Pan', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 0.0, 'to': 90.0, 'speed': 1.0});
    await start(t);
    await panel(t, PanelKind.move);
    expect(find.text('Over the moves below'), findsNothing);
  });

  Offset lane(WidgetTester t, double photo, double y) {
    final r = t.getRect(find.byType(TimelineView));
    final w = r.width - 94;
    return Offset(r.left + 94 + (photo + 0.5) / FakeEngine.n * w, r.top + y);
  }

  testWidgets('timeline: click seeks, handles set the section', (t) async {
    await start(t);
    await t.tapAt(lane(t, 50, 40));
    expect(e.made('seek_photo').last['f'], closeTo(50, 0.6));
    final from = lane(t, -0.5, 40) + const Offset(2, 0);
    await t.dragFrom(from, lane(t, 24.5, 40) - from, touchSlopX: 0);
    expect(e.edit['section'], [25, 100]);
    expect(e.made('settle'), hasLength(1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('timeline: scroll zooms around the mouse', (t) async {
    await start(t);
    final v = t.state<TimelineViewState>(find.byType(TimelineView));
    final at = lane(t, 30, 40);
    final p = TestPointer(1, PointerDeviceKind.mouse)..hover(at);
    await t.sendEventToBinding(p.scroll(const Offset(0, -400)));
    final (a, b) = v.range.value;
    expect(b - a, lessThan(60));
    expect(lane(t, 30, 40).dx - t.getRect(find.byType(TimelineView)).left - 94, closeTo(v.xOf(30), 1));
  });

  testWidgets('speed lane: presets, drag a point, right-click offers to remove it', (t) async {
    await start(t);
    await panel(t, PanelKind.speed);
    await t.tap(find.text('Ramp up'));
    await t.pump();
    List<dynamic> points() => (e.edit['speed'] as Map)['points'] as List;
    expect(points(), hasLength(2));
    expect((points().last as Map)['speed'], 3);
    const top = 22.0 + 54 + 46;
    final end = Offset(lane(t, 99, 0).dx, lane(t, 0, top).dy + TimelineViewState.speedTop(50, 3));
    await t.dragFrom(end, Offset(0, lane(t, 0, top + TimelineViewState.speedTop(50, 1)).dy - end.dy), touchSlopY: 0);
    expect((points().last as Map)['speed'], 1);
    await t.pump();
    final gone = await t.startGesture(Offset(end.dx, lane(t, 0, top + 25).dy), buttons: kSecondaryMouseButton, kind: PointerDeviceKind.mouse);
    await gone.up();
    await t.pumpAndSettle();
    await t.tap(find.text('Remove'));
    await t.pumpAndSettle();
    expect(points(), hasLength(1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('keyframes on the timeline: drag, menu, double-click, remove all', (t) async {
    e.edit['keys'] = <Json>[
      for (final f in [20.0, 50.0, 80.0]) {'f': f, 'yaw': 5.0, 'pitch': 0.0, 'roll': 0.0, 'zoom': 0.0, 'warmth': 0.0, 'ease': null},
    ];
    await start(t);
    List<Json> keys() => (e.edit['keys'] as List).cast<Json>();
    const y = 22.0 + 54 + 46 - 12;
    // Dragged to another photo, and never past its neighbour.
    await t.dragFrom(lane(t, 50, y), lane(t, 60, y) - lane(t, 50, y), touchSlopX: 0);
    expect(keys()[1]['f'], 60.0);
    await t.dragFrom(lane(t, 60, y), lane(t, 95, y) - lane(t, 60, y), touchSlopX: 0);
    expect(keys()[1]['f'], 79.0);
    await t.pump(const Duration(seconds: 1));

    // Its options are where it is.
    final r = await t.startGesture(lane(t, 20, y), buttons: kSecondaryMouseButton, kind: PointerDeviceKind.mouse);
    await r.up();
    await t.pumpAndSettle();
    expect(find.text('Go to photo 21'), findsOneWidget);
    await t.tap(find.text('Slow start'));
    await t.pumpAndSettle();
    expect(keys()[0]['ease'], 'in');

    // A double-click opens it.
    await t.tapAt(lane(t, 20, y));
    await t.pump(const Duration(milliseconds: 60));
    await t.tapAt(lane(t, 20, y));
    await t.pumpAndSettle();
    expect(find.text('Framing keyframes'), findsOneWidget);
    await t.tap(find.text('Remove all'));
    await t.pumpAndSettle();
    expect(keys(), isEmpty);
    expect(t.takeException(), isNull);
  });

  testWidgets('information on the picture, and a place for the sun', (t) async {
    await start(t);
    await panel(t, PanelKind.overlay);
    Future<void> press(String what) async {
      await Scrollable.ensureVisible(t.element(find.text(what)), alignment: 0.5);
      await t.pump();
      await t.tap(find.text(what));
      await t.pump();
    }

    await press('Sun');
    await press('Camera settings');
    final fx = e.edit['fx'] as Map;
    expect(fx['info'], ['camera', 'sun']);
    final field = find.widgetWithText(TextField, 'Where it was taken');
    await Scrollable.ensureVisible(t.element(field), alignment: 0.5);
    await t.pump();
    await t.enterText(field, 'somewhere');
    await t.pump();
    expect(find.text('Two numbers, such as 69.650, 18.960'), findsOneWidget);
    expect(fx['spot'], isNull);
    await t.enterText(field, '(69.65, 18.96)');
    await t.pump();
    expect(fx['spot'], [69.65, 18.96]);
    expect(t.takeException(), isNull);
  });

  testWidgets('without lining up, its settings are gone', (t) async {
    await start(t);
    await panel(t, PanelKind.steady);
    expect(find.text('Lock to'), findsOneWidget);
    await t.tap(find.text('Line up the photos'));
    await t.pump();
    expect(find.text('Lock to'), findsNothing);
    expect(find.text('How much'), findsNothing);
    expect(find.text('The photos stay exactly as they were taken.'), findsOneWidget);
  });

  testWidgets('the area is drawn on the photo at the playhead', (t) async {
    (e.edit['align'] as Map)['anchor'] = {'kind': 'area', 'x0': 0.4, 'y0': 0.5, 'x1': 0.6, 'y1': 0.65};
    await start(t);
    await panel(t, PanelKind.steady);
    expect(find.textContaining('Photo 11, at the playhead'), findsOneWidget);
    e.now = const Status(duration: 3.3, photo: 42, fov: 80, drawn: 1);
    e.emit({'event': 'edited'});
    await t.pump(const Duration(milliseconds: 50));
    await t.pump(const Duration(milliseconds: 50));
    expect(find.textContaining('Photo 43, at the playhead'), findsOneWidget);
    // The engine is told which photo that is, as the camera may have been turned later on.
    final box = t.getRect(find.descendant(of: find.byType(AreaPicker), matching: find.byType(GestureDetector)));
    await t.dragFrom(box.topLeft + const Offset(30, 30), const Offset(90, 50));
    await t.pump();
    expect(e.made('edit').last['patch'], {
      'align': {'anchor': allOf(containsPair('kind', 'area'), containsPair('photo', 42))},
    });
  });

  testWidgets('a lane name opens its panel', (t) async {
    await start(t);
    for (final (lane, shows) in [('Light', 'Even out the light'), ('Timing', 'Length of the video'), ('Framing', 'Recorded moves'), ('Photos', 'Trim timelapse')]) {
      await t.tap(find.descendant(of: find.byType(TimelineView), matching: find.text(lane)));
      await t.pumpAndSettle();
      expect(find.text(shows), findsOneWidget, reason: lane);
    }
  });

  testWidgets('double-clicking a lane opens what was pressed', (t) async {
    (e.edit['takes'] as List).add({'id': 3, 'name': 'Pan', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 10.0, 'to': 60.0, 'speed': 1.0});
    await start(t);
    Future<void> twice(double photo, double y) async {
      await t.tapAt(lane(t, photo, y));
      await t.pump(const Duration(milliseconds: 60));
      await t.tapAt(lane(t, photo, y));
      await t.pumpAndSettle();
    }

    await twice(70, 40);
    expect(find.byType(PhotoManager), findsOneWidget);
    expect(find.text('1 picked'), findsOneWidget);
    await t.tap(find.byTooltip('Close the photo manager').last);
    await t.pumpAndSettle();
    await twice(30, 22.0 + 54 + 12);
    expect(find.text('Turn it sideways'), findsOneWidget);
    await twice(30, 22.0 + 54 + 46 + 50 + 20);
    expect(find.text('Even out the light'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('a number field offers its presets in a menu, as on the phone', (t) async {
    double? got;
    await t.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: 160,
            child: NumberField(label: 'Length in seconds', value: 12, digits: 1, suffix: 's', presets: {15: '15 seconds', 30: '30 seconds'}, onDone: (v) => got = v),
          ),
        ),
      ),
    );
    await t.tap(find.byTooltip('Choose a length in seconds'));
    await t.pumpAndSettle();
    await t.tap(find.text('30 seconds').last);
    await t.pumpAndSettle();
    expect(got, 30);
  });

  testWidgets('length buttons set the length', (t) async {
    await start(t);
    await panel(t, PanelKind.speed);
    await t.tap(find.text('15 s'));
    expect(e.edit['pace'], {'length': 15});
  });

  testWidgets('every panel opens on desktop and phone sizes', (t) async {
    for (final size in const [Size(1480, 940), Size(1000, 620), Size(412, 915)]) {
      await start(t, size: size);
      for (final k in PanelKind.values.skip(1)) {
        await t.ensureVisible(find.byIcon(k.icon).last);
        await panel(t, k);
        final x = t.takeException();
        expect(x, isNull, reason: '$k at $size ${x is FlutterError ? x.toStringDeep() : ''}');
      }
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the slider works with arrow keys and tells screen readers its value', (t) async {
    final handle = t.ensureSemantics();
    var v = 0.0;
    await t.pumpWidget(
      MaterialApp(
        home: StatefulBuilder(
          builder: (_, set) => Dial(label: 'Warmth', value: v, min: -1, max: 1, reset: 0, show: (v) => v.toStringAsFixed(2), onChanged: (x) => set(() => v = x)),
        ),
      ),
    );
    final s = find.byType(SpokenSlider);
    expect(
      t.getSemantics(s),
      matchesSemantics(
        label: 'Warmth',
        value: '0.00',
        increasedValue: '0.04',
        decreasedValue: '-0.04',
        isSlider: true,
        hasEnabledState: true,
        isEnabled: true,
        isFocusable: true,
        hasIncreaseAction: true,
        hasDecreaseAction: true,
        hasFocusAction: true,
      ),
    );
    await t.sendKeyEvent(LogicalKeyboardKey.tab);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    expect(v, closeTo(0.04, 1e-9));
    handle.dispose();
  });

  testWidgets('export: the chosen shape at a chosen size, plus the raw 360, progress, result', (t) async {
    await start(t);
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    expect(find.textContaining('wait for review'), findsNothing);
    // Only the shape chosen at the top; no other shapes to pick.
    expect(find.text('16:9'), findsNothing);
    await t.tap(find.text('4K'));
    await t.tap(find.text('Also the raw 360 video'));
    await t.pump();
    await t.tap(find.text('Export 2 videos'));
    await t.pump();
    expect(e.made('export').single['presets'], [
      {'preset': 'vertical', 'w': 2160, 'h': 3840, 'name': '9-16'},
      'full360',
    ]);
    e.emit({'event': 'export', 'state': 'preparing', 'done': 3, 'total': 8});
    await t.pump();
    expect(find.text('Making AI in-betweens, 3 of 8'), findsOneWidget);
    e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 2, 'done': 30, 'total': 100, 'left': 12.0});
    await t.pump();
    expect(find.textContaining('Video 1 of 2. 30% done, about 12 s left'), findsOneWidget);
    e.emit({
      'event': 'export',
      'state': 'done',
      'item': 1,
      'items': 2,
      'report': {'path': r'C:\v\night vertical.mp4', 'seconds': 3.3, 'took': 2.0, 'bytes': 9000000},
    });
    e.emit({'event': 'export', 'state': 'failed', 'item': 2, 'items': 2, 'message': 'The disk is full.'});
    e.emit({'event': 'export', 'state': 'idle'});
    await t.pump();
    expect(find.text('night vertical.mp4'), findsOneWidget);
    expect(find.text('The disk is full.'), findsOneWidget);
    expect(find.text('Not everything worked'), findsOneWidget);
  });

  testWidgets('export: a tiny planet is square; the whole 360 needs no size', (t) async {
    (e.edit['view'] as Map)['projection'] = 'planet';
    await start(t);
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    await t.tap(find.text('1080p'));
    await t.pump();
    // The size and the raw 360 choice are remembered from the test before, as in the app.
    await t.tap(find.textContaining(RegExp(r'^Export (video|2 videos)$')));
    await t.pump();
    expect((e.made('export').single['presets'] as List).first, {'preset': 'planet', 'w': 1080, 'h': 1080, 'name': 'planet'});
  });

  testWidgets('engine errors reach the user', (t) async {
    await start(t);
    e.fail = 'The card is full.';
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('The card is full.'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('a pulled card is shown until it is back', (t) async {
    await start(t);
    e.emit({'event': 'card_gone'});
    await t.pump();
    expect(find.textContaining('The card is gone'), findsOneWidget);
    e.emit({'event': 'card_back'});
    await t.pump();
    expect(find.textContaining('The card is gone'), findsNothing);
  });
}
