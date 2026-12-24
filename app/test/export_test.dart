/// The export sheet: what it offers, what it says before, and what it says afterwards.
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/export_sheet.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());
  tearDown(() => onPhone = false);

  Finder inSheet(Finder f) => find.descendant(of: find.byType(ExportSheet), matching: f);
  final go = find.widgetWithText(FilledButton, 'Export video');
  Future<void> press(WidgetTester t, String what) async {
    await t.ensureVisible(inSheet(find.text(what)));
    await t.tap(inSheet(find.text(what)));
    await t.pump();
  }

  Future<void> sheet(WidgetTester t, {Size size = const Size(1480, 940)}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    await t.tap(onPhone ? find.byTooltip('Export') : find.text('Export'));
    await t.pumpAndSettle();
    // What another test chose is remembered, as in the app.
    if (inSheet(find.byWidgetPredicate((w) => w is CheckboxListTile && w.value == true)).evaluate().isNotEmpty) await press(t, 'Also the raw 360 video');
    if (inSheet(find.text('30')).evaluate().isNotEmpty) await press(t, '30');
    e.calls.clear();
  }

  testWidgets('an export where nothing worked says that it failed', (t) async {
    await sheet(t);
    await t.tap(go);
    await t.pump();
    e
      ..emit({'event': 'export', 'state': 'failed', 'item': 1, 'items': 1, 'message': 'The disk is full.'})
      ..emit({'event': 'export', 'state': 'idle'});
    await t.pump();
    expect(find.text('The export failed'), findsOneWidget);
    expect(find.text('Not everything worked'), findsNothing);
    expect(inSheet(find.text('The disk is full.')), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('a video can have 60 pictures a second, the whole 360 too', (t) async {
    await sheet(t);
    await press(t, '1080p');
    await press(t, '60');
    await press(t, 'Also the raw 360 video');
    await press(t, 'Export 2 videos');
    expect(e.made('export').single['presets'], [
      {'preset': 'vertical', 'w': 1080, 'h': 1920, 'name': '9-16', 'fps': 60},
      {'preset': 'full360', 'fps': 60},
    ]);
    e.emit({'event': 'export', 'state': 'idle'});
    await t.pumpAndSettle();
    // Remembered, and back to 30 it asks for nothing special.
    await press(t, 'Also the raw 360 video');
    await press(t, '30');
    await t.tap(go);
    await t.pump();
    expect((e.made('export').last['presets'] as List).single, {'preset': 'vertical', 'w': 1080, 'h': 1920, 'name': '9-16'});
  });

  testWidgets('the sheet says how large the videos will be, and waits when they do not fit', (t) async {
    await sheet(t);
    await press(t, '1080p');
    expect(find.text('About 190 MB'), findsOneWidget);
    expect(t.widget<FilledButton>(go).onPressed, isNotNull);
    e.size = {'bytes': 3200000000, 'free': 1100000000};
    await press(t, '4K');
    expect(e.made('export_size').last['presets'], [
      {'preset': 'vertical', 'w': 2160, 'h': 3840, 'name': '9-16'},
    ]);
    final wrong = find.text('3.2 GB, and 1.1 GB is free');
    expect(t.widget<Text>(wrong).style?.color, Tone.brake);
    expect(t.widget<FilledButton>(go).onPressed, isNull);
    // Room nobody knows of stops nothing, nor does an engine that can't say.
    e.size = {'bytes': 3200000000, 'free': null};
    await press(t, '720p');
    expect(find.text('About 3.2 GB'), findsOneWidget);
    expect(t.widget<FilledButton>(go).onPressed, isNotNull);
    e.size = null;
    await press(t, '1080p');
    expect(find.textContaining('About'), findsNothing);
    expect(t.widget<FilledButton>(go).onPressed, isNotNull);
  });

  testWidgets('after an export the sheet asks anew what is free', (t) async {
    await sheet(t);
    await press(t, '4K');
    await t.tap(go);
    await t.pump();
    // The first video took the room of a second one.
    e.size = {'bytes': 3200000000, 'free': 1100000000};
    e
      ..emit({
        'event': 'export',
        'state': 'done',
        'item': 1,
        'items': 1,
        'report': {'path': r'C:\v\night.mp4', 'seconds': 3.3, 'took': 2.0, 'bytes': 9000000},
      })
      ..emit({'event': 'export', 'state': 'idle'});
    await t.pump();
    await press(t, 'Export another');
    expect(find.text('3.2 GB, and 1.1 GB is free'), findsOneWidget);
    expect(t.widget<FilledButton>(go).onPressed, isNull);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('the picture at the playhead can be saved', (t) async {
    await sheet(t);
    await press(t, '1080p');
    await press(t, 'Save this picture');
    await t.pumpAndSettle();
    final asked = e.made('save_picture').single;
    expect((asked['w'], asked['h']), (1080, 1920));
    expect(asked['folder'], isNotEmpty);
    expect(find.text('First night.jpg'), findsOneWidget);
    expect(find.text('Show file'), findsOneWidget);
    expect(find.textContaining('could not be read'), findsNothing);
    e.poor = [5];
    await press(t, 'Save this picture');
    await t.pumpAndSettle();
    expect(find.text('Photo 5 could not be read in full, so its small preview is used.'), findsOneWidget);
    e.fail = 'The disk is full.';
    await press(t, 'Save this picture');
    await t.pumpAndSettle();
    expect(inSheet(find.text('The disk is full.')), findsOneWidget);
    expect(find.text('First night.jpg'), findsNothing);
    expect(find.textContaining('could not be read'), findsNothing);
  });

  testWidgets('the result tells the size made, and photos shown from their small preview', (t) async {
    await sheet(t);
    await t.tap(go);
    await t.pump();
    Future<void> done(Json more) async {
      e.emit({
        'event': 'export',
        'state': 'done',
        'item': 1,
        'items': 1,
        'report': {'path': r'C:\v\night.mp4', 'seconds': 3.3, 'took': 2.0, 'bytes': 9000000, ...more},
      });
      await t.pump();
    }

    await done({'w': 1080, 'h': 1920, 'fps': 60, 'poor': [479]});
    expect(find.text('1080 x 1920, 60 a second, 3.3 s, 9 MB, made in 2 s'), findsOneWidget);
    expect(find.text('Photo 479 could not be read in full, so its small preview is used.'), findsOneWidget);
    await done({'w': 3840, 'h': 1920, 'fps': 30, 'poor': [3, 7, 12]});
    expect(find.text('3840 x 1920, 3.3 s, 9 MB, made in 2 s'), findsOneWidget);
    expect(find.text('Photos 3, 7 and 12 could not be read in full, so their small previews are used.'), findsOneWidget);
    await done({'poor': [for (var i = 1; i < 21; i++) i]});
    expect(find.text('3.3 s, 9 MB, made in 2 s'), findsOneWidget);
    expect(find.text('20 photos could not be read in full, so their small previews are used.'), findsOneWidget);
    expect(find.textContaining('less sharp'), findsNothing);
    await done({'soft': true});
    expect(find.text('A little less sharp, as the graphics card is short of memory.'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('a size the photos are not sharp enough for says so', (t) async {
    const soft = 'The photos are not this sharp at this zoom.';
    await sheet(t);
    for (final (size, yes) in const [('1080p', false), ('1440p', true), ('4K', true), ('720p', false)]) {
      await press(t, size);
      expect(find.text(soft), yes ? findsOneWidget : findsNothing, reason: size);
    }
    await t.pumpWidget(const SizedBox());
    // A flat photo of 6000 pixels, seen as it is and closer.
    e.photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0};
    e.edit['view'] = {...e.edit['view'] as Json, 'aspect': 1.5, 'fov': 74.0, 'pitch': 0.0};
    e.now = const Status(duration: 3.3, photo: 10, fov: 74);
    await sheet(t);
    await press(t, '4K');
    expect(find.text(soft), findsNothing);
    await t.pumpWidget(const SizedBox());
    e.now = const Status(duration: 3.3, photo: 10, fov: 30);
    await sheet(t);
    expect(find.text(soft), findsOneWidget);
    await press(t, '720p');
    expect(find.text(soft), findsNothing);
  });

  testWidgets('the whole 360 says what it comes without', (t) async {
    (e.edit['view'] as Map)['projection'] = 'full';
    await sheet(t);
    expect(find.textContaining('Without framing, camera moves or clock.'), findsOneWidget);
    expect(find.text('1080p'), findsNothing);
  });

  testWidgets('the sheet fits on a phone, with everything in it', (t) async {
    onPhone = true;
    e.size = {'bytes': 3200000000, 'free': 1100000000};
    for (final size in const [Size(411, 890), Size(360, 640), Size(890, 390)]) {
      await sheet(t, size: size);
      expect(t.takeException(), isNull, reason: '$size');
      await t.ensureVisible(find.text('Save this picture'));
      await t.pumpAndSettle();
      expect(find.text('Save this picture').hitTestable(), findsOneWidget, reason: '$size');
      e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 1, 'done': 30, 'total': 100, 'left': 12.0});
      await t.pump();
      expect(find.text('Cancel export'), findsOneWidget);
      expect(t.takeException(), isNull, reason: 'running at $size');
      e.emit({'event': 'export', 'state': 'idle'});
      await t.pumpWidget(const SizedBox());
    }
  });
}
