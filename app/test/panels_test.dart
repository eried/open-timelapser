/// The panels do what they say, and say what is.
library;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/gap_explorer.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/manager.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/point_card.dart';
import 'package:opentimelapser/session.dart' show Session, log2, num_;
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/timing_editor.dart' show KeysEditor, NumberField;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());
  tearDown(() => onPhone = false);

  Future<Session> start(WidgetTester t, PanelKind k, {Size size = const Size(1480, 940)}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    if (k != PanelKind.photos) {
      await t.ensureVisible(find.byIcon(k.icon).last);
      await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
      await t.pump(const Duration(milliseconds: 300));
    }
    e.calls.clear();
    return t.widget<Editor>(find.byType(Editor)).session;
  }

  /// Changed by something else than the screens, such as Undo.
  Future<void> changed(WidgetTester t) async {
    e.emit({'event': 'edited', 'frames': true});
    await t.pump();
    await t.pump(const Duration(milliseconds: 100));
  }

  /// The playhead goes elsewhere, which is no news for the panels.
  Future<void> playhead(WidgetTester t, Session s, double photo) async {
    e.now = Status(duration: 3.3, photo: photo, fov: 80, drawn: 1);
    s.poke();
    await t.pump(const Duration(milliseconds: 50));
    await t.pump(const Duration(milliseconds: 50));
  }

  Future<void> press(WidgetTester t, Finder f) async {
    await Scrollable.ensureVisible(t.element(f), alignment: 0.4);
    await t.pump();
    await t.tap(f);
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
  }

  Json fx() => (e.edit['fx'] as Map).cast<String, dynamic>();
  Finder field(String label) => find.widgetWithText(TextField, label);
  String textOf(WidgetTester t, Finder f) => t.widget<TextField>(f).controller!.text;
  SpokenSlider slider(WidgetTester t, String label) => t.widget(find.byWidgetPredicate((w) => w is SpokenSlider && w.label == label));
  Finder lit(String what) => find.ancestor(of: find.text(what), matching: find.byWidgetPredicate((w) => w is Semantics && w.properties.selected == true));
  Json take(int id, {String join = 'replace', String name = 'Pan'}) => {
    'id': id, 'name': name, 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 1.0, 'join': join, 'strength': 0.5, //
  };
  Json key(double f, {double yaw = 5}) => {'f': f, 'yaw': yaw, 'pitch': 0.0, 'roll': 0.0, 'zoom': 0.0, 'warmth': 0.0};

  group('Timing', () {
    testWidgets('a length typed on a phone counts when another panel is opened', (t) async {
      onPhone = true;
      await start(t, PanelKind.speed, size: const Size(411, 890));
      await t.enterText(find.byType(EditableText).first, '20');
      await t.pump();
      expect(e.made('edit'), isEmpty);
      await t.tap(find.byIcon(PanelKind.effects.icon));
      await t.pump(const Duration(milliseconds: 300));
      expect((e.made('edit').first['patch'] as Map)['pace'], {'length': 20.0});
      await t.pump(const Duration(seconds: 1));
    });

    testWidgets('a number that can not be had gives way to the one that counts', (t) async {
      final asked = <double>[];
      await t.pumpWidget(
        MaterialApp(
          home: Scaffold(body: NumberField(label: 'Length', value: 20.8, digits: 1, onDone: asked.add)),
        ),
      );
      for (final leave in [() => t.testTextInput.receiveAction(TextInputAction.done), () async => FocusManager.instance.primaryFocus?.unfocus()]) {
        asked.clear();
        await t.enterText(find.byType(TextField), '1');
        await leave();
        await t.pump();
        expect(asked, [1]);
        await t.pump(const Duration(milliseconds: 600));
        expect(textOf(t, find.byType(TextField)), '20.8');
      }
    });

    testWidgets('only lengths that can be had are offered, and the slider ends there', (t) async {
      e.photos = {'count': 5000};
      e.more = {'duration': 5000 / 30, 'rate': 30.0};
      await start(t, PanelKind.speed);
      expect(find.text('7 s'), findsNothing);
      expect(find.text('15 s'), findsNothing);
      expect(find.text('30 s'), findsOneWidget);
      expect(slider(t, 'Photos per second').max, closeTo(log2(240), 0.01));
      // The engine knows better, where it says so.
      e.more = {...e.more, 'shortest': 10.0, 'longest': 10000.0};
      await changed(t);
      expect(find.text('7 s'), findsNothing);
      expect(find.text('15 s'), findsOneWidget);
      expect(slider(t, 'Photos per second').max, closeTo(log2(500), 0.01));
    });

    testWidgets('a fast video says how many photos it skips', (t) async {
      e.more = {'rate': 82.13};
      await start(t, PanelKind.speed);
      expect(find.textContaining('blended together'), findsNothing);
      expect(find.text('At this speed about 1 in 4 photos is skipped.'), findsOneWidget);
      e.more = {'rate': 120.0};
      await changed(t);
      expect(find.text('At this speed about 3 in 4 photos are skipped.'), findsOneWidget);
      e.more = {'rate': 40.0};
      await changed(t);
      expect(find.textContaining('skipped'), findsNothing);
      // Without fading, a photo between two pictures is not seen at all.
      e.edit['blend'] = 'hold';
      await changed(t);
      expect(find.text('At this speed about 1 in 4 photos is skipped.'), findsOneWidget);
    });

    testWidgets('a new point begins at the speed the lane has there, and one already there stays', (t) async {
      e.edit['speed'] = {
        'enabled': true,
        'steps': false,
        'points': [
          {'f': 20.0, 'speed': 3.0},
          {'f': 60.0, 'speed': 1.0},
        ],
      };
      // A move's own recorded speed is in the curve, but not in the lane.
      e.curve = {...e.curve, 'speed': 4.0, 'track': 2.0};
      List<Object?> points() => [for (final p in (e.edit['speed'] as Map)['points'] as List) ((p as Map)['f'], p['speed'])];
      final s = await start(t, PanelKind.speed);
      await playhead(t, s, 20);
      await press(t, find.text('Edit the points'));
      final add = find.descendant(of: find.byType(Dialog), matching: find.widgetWithIcon(OutlinedButton, Icons.add));
      await t.tap(add, warnIfMissed: false);
      await t.pump();
      expect(points(), [(20.0, 3.0), (60.0, 1.0)]);
      await playhead(t, s, 40);
      await t.tap(add);
      await t.pump();
      expect(points(), [(20.0, 3.0), (40.0, 2.0), (60.0, 1.0)]);
      await t.pumpWidget(const SizedBox());

      onPhone = true;
      e.edit['speed'] = {
        'enabled': true,
        'steps': false,
        'points': [
          {'f': 20.0, 'speed': 3.0},
        ],
      };
      await start(t, PanelKind.speed, size: const Size(411, 890));
      await press(t, find.byTooltip('Add a point here'));
      expect(points(), [(20.0, 3.0), (40.0, 2.0)]);
    });

    testWidgets('the speed made from a song stays until it is taken off, and goes with the song', (t) async {
      Json song() => {...e.edit['music'] as Json, 'path': '/music/song.oga', 'follow': true, 'wave': [0.5, 0.5]};
      const points = [
        {'f': 20.0, 'speed': 3.0},
        {'f': 60.0, 'speed': 1.0},
      ];
      e.edit['music'] = song();
      e.edit['speed'] = <String, dynamic>{'enabled': true, 'steps': false, 'points': points};
      await start(t, PanelKind.speed);
      await press(t, find.text('Keep it up to date'));
      expect((e.edit['music'] as Map)['follow'], false);
      expect((e.edit['speed'] as Map)['enabled'], true);
      expect(find.text('Apply again'), findsOneWidget);
      await press(t, find.text('No speed changes'));
      expect((e.edit['speed'] as Map)['enabled'], false);
      expect((e.edit['speed'] as Map)['points'], points);
      expect(find.text('Apply to the speed'), findsOneWidget);
      // The same when the song goes.
      e.edit['music'] = song();
      e.edit['speed'] = <String, dynamic>{'enabled': true, 'steps': false, 'points': points};
      await changed(t);
      await press(t, find.bySemanticsLabel('Remove the song'));
      expect((e.edit['music'] as Map)['path'], isNull);
      expect((e.edit['speed'] as Map)['enabled'], false);
      expect((e.edit['speed'] as Map)['points'], points);
    });

    testWidgets('changed by hand, the speed can follow the song again', (t) async {
      e.edit['music'] = {...e.edit['music'] as Json, 'path': '/music/song.oga', 'follow': true, 'wave': [0.5]};
      e.edit['speed'] = <String, dynamic>{'enabled': true, 'steps': false, 'points': <Json>[{'f': 20.0, 'speed': 3.0}]};
      await start(t, PanelKind.speed);
      e.edit['music'] = {...e.edit['music'] as Json, 'follow': false};
      e.edit['speed'] = <String, dynamic>{'enabled': true, 'steps': false, 'points': <Json>[]};
      await changed(t);
      await t.pumpAndSettle();
      expect(find.text('The speed is yours now and no longer follows the song.'), findsOneWidget);
      await t.tap(find.text('Follow again'));
      await t.pumpAndSettle();
      expect((e.edit['music'] as Map)['follow'], true);
    });

    testWidgets('a song that is gone says so, and can be chosen again', (t) async {
      e.edit['music'] = {...e.edit['music'] as Json, 'path': '/music/song.oga', 'wave': [0.5]};
      await start(t, PanelKind.speed);
      expect(find.text('Choose a song'), findsNothing);
      e.more = {'song_gone': true};
      await changed(t);
      expect(find.text('The song is not where it was.'), findsOneWidget);
      expect(find.text('Choose a song'), findsOneWidget);
    });
  });

  group('Framing', () {
    testWidgets('while a recorded move is in charge, the view has no sliders that do nothing', (t) async {
      e.edit['takes'] = <Json>[take(1)];
      await start(t, PanelKind.move);
      expect(find.text('Direction'), findsNothing);
      expect(find.textContaining('A recorded move is in charge'), findsOneWidget);
      e.edit['takes'] = <Json>[take(1, join: 'add')];
      await changed(t);
      expect(find.text('Direction'), findsOneWidget);
      e.edit['takes'] = <Json>[];
      e.edit['keys'] = <Json>[key(20)];
      await changed(t);
      expect(find.text('Direction'), findsOneWidget);
      expect(find.text('Keyframes start from this view.'), findsOneWidget);
    });

    testWidgets('a move that is mixed can still be changed when it is alone', (t) async {
      e.edit['takes'] = <Json>[take(1, join: 'mix')];
      await start(t, PanelKind.move);
      await press(t, find.text('Pan'));
      for (final how in ['Replace', 'Mix', 'Add on top']) {
        expect(find.text(how), findsOneWidget, reason: how);
      }
    });

    testWidgets('a move can be given a name', (t) async {
      e.edit['takes'] = <Json>[take(1)];
      await start(t, PanelKind.move);
      await press(t, find.text('Pan'));
      await press(t, find.widgetWithText(TextButton, 'Rename'));
      await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), ' Mountains ');
      await t.tap(find.widgetWithText(FilledButton, 'Rename'));
      await t.pumpAndSettle();
      expect(e.made('take').last, {'op': 'take', 'id': 1, 'name': 'Mountains'});
    });

    testWidgets('a move that follows the aurora says what it follows, a recorded one does not', (t) async {
      final how = {'follow': 'all', 'change': 0.3, 'along': 0.0, 'height': 0.0, 'calm': 0.5, 'ahead': 0.0, 'ground': 0.15, 'faint': 0.5, 'zoom': 0.0, 'fov': 65.0};
      e.edit['takes'] = <Json>[take(1), {...take(2), 'name': 'Aurora', 'aurora': how}];
      await start(t, PanelKind.move);
      await press(t, find.text('Aurora'));
      expect(find.text('Goes over to another patch'), findsNothing);
      expect(find.text('Use the recorded speed'), findsNothing);
      expect(find.text('At least 15%'), findsOneWidget);
      await press(t, find.text('Brightest'));
      expect(e.made('take').last, {'op': 'take', 'id': 2, 'aurora': {'follow': 'bright'}});
      await press(t, find.text('Pan'));
      expect(find.text('What it follows'), findsNothing);
      expect(find.text('Use the recorded speed'), findsOneWidget);
      expect(t.takeException(), isNull);
    });

    testWidgets('pressed twice, Follow the aurora adds one move', (t) async {
      await start(t, PanelKind.move);
      final follow = find.text('Follow the aurora');
      await Scrollable.ensureVisible(t.element(follow), alignment: 0.4);
      await t.pump();
      await t.tap(follow);
      await t.tap(follow, warnIfMissed: false);
      await t.pump();
      await t.tap(follow, warnIfMissed: false);
      expect(e.made('tool'), hasLength(1));
      // Done, it can be asked for again.
      e.emit({'event': 'tool', 'name': 'aurora'});
      await t.pump();
      await t.tap(follow);
      expect(e.made('tool'), hasLength(2));
    });

    testWidgets('the keyframe button knows when the playhead stands on a keyframe', (t) async {
      e.edit['keys'] = <Json>[key(50)];
      final s = await start(t, PanelKind.move);
      expect(find.text('Add keyframe'), findsOneWidget);
      await playhead(t, s, 50);
      expect(find.text('Update keyframe'), findsOneWidget);
      await playhead(t, s, 70);
      expect(find.text('Add keyframe'), findsOneWidget);
    });

    testWidgets('a keyframe has a warmth of its own, in the table and on a phone', (t) async {
      e.edit['keys'] = <Json>[key(10), key(50)];
      await start(t, PanelKind.move);
      await press(t, find.text('Edit all'));
      expect(find.text('Warmth'), findsOneWidget);
      expect(t.takeException(), isNull);
      // Photo, sideways, up and down, tilt, zoom, warmth.
      await t.enterText(find.byType(TextField).at(5), '-30');
      await t.testTextInput.receiveAction(TextInputAction.done);
      await t.pump();
      expect(num_(((e.edit['keys'] as List)[0] as Map)['warmth']), closeTo(-0.3, 1e-9));
      await t.pump(const Duration(seconds: 1));
      await t.pumpWidget(const SizedBox());

      onPhone = true;
      e.now = const Status(duration: 3.3, photo: 10, fov: 80);
      await start(t, PanelKind.move, size: const Size(411, 890));
      await press(t, find.text('Warmth'));
      expect(find.descendant(of: find.byType(KeyCard), matching: find.text('-30')), findsOneWidget);
    });

    testWidgets('the way to the next keyframe can glide through, and go once around', (t) async {
      e.edit['keys'] = <Json>[key(10), key(50, yaw: -20), key(80)];
      List<Json> keys() => [for (final k in e.edit['keys'] as List) (k as Map).cast<String, dynamic>()];
      await start(t, PanelKind.move);
      await press(t, find.text('Edit all'));
      Future<void> pick(String what) async {
        await t.tap(find.byType(DropdownButton<String?>).first);
        await t.pumpAndSettle();
        await t.tap(find.text(what).last);
        await t.pumpAndSettle();
      }

      await pick('Glide through');
      expect(keys()[0]['ease'], 'through');
      await pick('Once around, right');
      expect((keys()[0]['ease'], keys()[0]['turns']), ('through', 1));
      expect(find.text('Glide through, once around'), findsOneWidget);
      await pick('Once around, left');
      expect((keys()[0]['ease'], keys()[0]['turns']), ('through', -1));
      await pick('No extra turn');
      expect((keys()[0]['ease'], num_(keys()[0]['turns'])), ('through', 0));
      expect(keys()[1].containsKey('turns'), isFalse);
      await t.pumpWidget(const SizedBox());

      onPhone = true;
      e.now = const Status(duration: 3.3, photo: 10, fov: 80);
      await start(t, PanelKind.move, size: const Size(411, 890));
      Future<void> choose(String what) async {
        await press(t, find.byTooltip('How it gets to the next one'));
        await t.pumpAndSettle();
        await t.ensureVisible(find.text(what));
        await t.tap(find.text(what));
        await t.pumpAndSettle();
      }

      await choose('Once around, right');
      expect((keys()[0]['ease'], keys()[0]['turns']), ('through', 1));
      await choose('Straight');
      expect((keys()[0]['ease'], keys()[0]['turns']), ('linear', 1), reason: 'the turn stays');
    });

    testWidgets('a shape that saves none of it says so', (t) async {
      (e.edit['view'] as Map)['projection'] = 'full';
      for (final k in [PanelKind.move, PanelKind.overlay]) {
        await start(t, k);
        expect(find.text('The full 360 video is saved without this.'), findsOneWidget, reason: k.label);
        await t.pumpWidget(const SizedBox());
      }
      (e.edit['view'] as Map)['projection'] = 'flat';
      await start(t, PanelKind.move);
      expect(find.text('The full 360 video is saved without this.'), findsNothing);
    });
  });

  group('Overlay', () {
    testWidgets('a place is taken the way maps write it, south and west too', (t) async {
      (e.edit['fx'] as Map)['info'] = ['sun'];
      await start(t, PanelKind.overlay);
      final where = field('Where it was taken');
      await Scrollable.ensureVisible(t.element(where), alignment: 0.5);
      for (final (text, lat, long) in const [
        ('69.65, 18.96', 69.65, 18.96),
        ('33.45° S, 70.67° W', -33.45, -70.67),
        ('−33.45, −70.67', -33.45, -70.67),
        ('33.45°s 70.67°w', -33.45, -70.67),
        ('S 33.45 W 70.67', -33.45, -70.67),
        ('70.67 W, 33.45 S', -33.45, -70.67),
        ('33°27′00″S 70°40′12″W', -33.45, -70.67),
        ("69°39'00.0\"N 18°57'36.0\"E", 69.65, 18.96),
      ]) {
        (e.edit['fx'] as Map)['spot'] = null;
        await t.enterText(where, '');
        await t.enterText(where, text);
        await t.pump();
        final spot = fx()['spot'] as List?;
        expect(spot, isNotNull, reason: text);
        expect(num_(spot![0]), closeTo(lat, 0.001), reason: text);
        expect(num_(spot[1]), closeTo(long, 0.001), reason: text);
      }
      // What was understood is shown.
      await t.enterText(where, '33.45° S, 70.67° W');
      await t.pump();
      expect(find.text('33.450° S, 70.670° W'), findsOneWidget);
      (e.edit['fx'] as Map)['spot'] = null;
      await t.enterText(where, 'somewhere, 12');
      await t.pump();
      expect(fx()['spot'], isNull);
    });

    testWidgets('the fields show what Undo brings back', (t) async {
      (e.edit['fx'] as Map)
        ..['clock'] = true
        ..['info'] = ['sun'];
      await start(t, PanelKind.overlay);
      final place = field('Place');
      await Scrollable.ensureVisible(t.element(place), alignment: 0.5);
      await t.enterText(place, 'Abisko');
      await t.pump();
      expect(fx()['place'], 'Abisko');
      (e.edit['fx'] as Map)['place'] = 'Tromsø';
      await changed(t);
      expect(textOf(t, place), 'Tromsø');

      final where = field('Where it was taken');
      await Scrollable.ensureVisible(t.element(where), alignment: 0.5);
      await t.enterText(where, '69.65, 18.96');
      await t.pump();
      expect(textOf(t, where), '69.65, 18.96', reason: 'left as it was typed');
      (e.edit['fx'] as Map)['spot'] = null;
      await changed(t);
      expect(textOf(t, where), '');

      await press(t, find.text('Write the format'));
      expect(fx()['clock_format'], isNotEmpty);
      expect(find.textContaining('One line per row'), findsOneWidget);
      (e.edit['fx'] as Map)['clock_format'] = '';
      await changed(t);
      expect(find.textContaining('One line per row'), findsNothing);
      // Emptied by hand, it stays to be written in.
      await press(t, find.text('Write the format'));
      await t.enterText(find.byWidgetPredicate((w) => w is TextField && w.maxLines == 4), '');
      await t.pump();
      expect(find.textContaining('One line per row'), findsOneWidget);
    });

    testWidgets('a written format puts the choices away that it replaces', (t) async {
      (e.edit['fx'] as Map)
        ..['clock'] = true
        ..['clock_format'] = 'HH:mm';
      await start(t, PanelKind.overlay);
      for (final gone in ['Milliseconds', '12 hours', 'Date below']) {
        expect(find.text(gone), findsNothing, reason: gone);
      }
      await press(t, find.text('Write the format'));
      for (final back in ['Milliseconds', '12 hours', 'Date below']) {
        expect(find.text(back), findsOneWidget, reason: back);
      }
    });

    testWidgets('a place alone can be moved and sized', (t) async {
      await start(t, PanelKind.overlay);
      expect(find.text('Position'), findsNothing);
      (e.edit['fx'] as Map)['place'] = 'Abisko';
      await changed(t);
      expect(find.text('Position'), findsOneWidget);
      expect(find.text('Font'), findsOneWidget);
      expect(find.textContaining('the boxes on the picture'), findsOneWidget);
      expect(find.byTooltip('Drag to move the place'), findsOneWidget);
      expect(find.byTooltip('Drag to move the clock'), findsNothing);
      // Information is written in that font too.
      (e.edit['fx'] as Map)
        ..['place'] = ''
        ..['info'] = ['photo'];
      await changed(t);
      expect(find.text('Position'), findsNothing);
      expect(find.text('Font'), findsOneWidget);
    });

    testWidgets('the moon goes along when the clock gets another corner', (t) async {
      (e.edit['fx'] as Map)
        ..['clock'] = true
        ..['moon'] = true;
      await start(t, PanelKind.overlay);
      expect(lit('With the clock'), findsOneWidget);
      await press(t, find.text('Top right').first);
      expect((fx()['clock_at'], fx()['moon_at']), ('top_right', 'top_right'));
      expect(lit('With the clock'), findsOneWidget);
      // One put elsewhere stays there.
      (e.edit['fx'] as Map)['moon_at'] = 'top_left';
      await changed(t);
      await press(t, find.text('Bottom right').first);
      expect((fx()['clock_at'], fx()['moon_at']), ('bottom_right', 'top_left'));
    });

    testWidgets('a wrong camera clock is put right by the real time of the first photo', (t) async {
      (e.edit['fx'] as Map)['clock'] = true;
      await start(t, PanelKind.overlay);
      expect(find.text('2 April 2026, 22:31'), findsOneWidget);
      Future<void> set(String text) async {
        await press(t, find.text('Set the time'));
        await t.pumpAndSettle();
        await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), text);
        await t.pump();
        await t.tap(find.widgetWithText(FilledButton, 'Set'));
        await t.pumpAndSettle();
      }

      await set('2 April 2026, 22:38');
      expect(fx()['clock_shift'], 7);
      expect(find.text('2 April 2026, 22:38'), findsOneWidget);
      await set('2031-04-02 22:31');
      expect(fx()['clock_shift'], (365 * 5 + 1) * 24 * 60);
      expect(find.text('2 April 2031, 22:31'), findsOneWidget);
      expect(t.takeException(), isNull);
      // Something that is no time is not taken.
      await press(t, find.text('Set the time'));
      await t.pumpAndSettle();
      await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), 'yesterday');
      await t.pump();
      expect(t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Set')).onPressed, isNull);
    });

    testWidgets('the built-in font has one name everywhere', (t) async {
      (e.edit['fx'] as Map)['clock'] = true;
      await start(t, PanelKind.overlay);
      expect(find.textContaining('Barlow Condensed (built in)'), findsOneWidget);
      await press(t, find.text('Change'));
      await t.pumpAndSettle();
      expect(find.widgetWithText(ListTile, 'Barlow Condensed (built in)'), findsOneWidget);
      expect(find.textContaining('Roboto'), findsNothing);
      await t.tap(find.text('Arial'));
      await t.pumpAndSettle();
      expect(find.text('Arial'), findsOneWidget);
    });
  });

  group('Choices', () {
    testWidgets('pressing what is already chosen changes nothing', (t) async {
      (e.edit['align'] as Map)['anchor'] = {'kind': 'area', 'x0': 0.1, 'y0': 0.2, 'x1': 0.3, 'y1': 0.4};
      await start(t, PanelKind.steady);
      await press(t, find.text('Area I draw'));
      expect(e.made('edit'), isEmpty);
      await t.pumpWidget(const SizedBox());

      e.edit['music'] = {
        ...e.edit['music'] as Json,
        'path': '/music/song.oga',
        'wave': [0.5],
        'find': {...(e.edit['music'] as Json)['find'] as Json, 'own': 90.0, 'hits': false},
      };
      await start(t, PanelKind.speed);
      await press(t, find.byTooltip('How beats are found'));
      await t.pumpAndSettle();
      await t.tap(find.text('My own tempo').last);
      await t.pumpAndSettle();
      expect(((e.edit['music'] as Map)['find'] as Map)['own'], 90.0);
      expect(e.made('edit'), isEmpty);
      await t.pumpWidget(const SizedBox());

      // Colours are worked out anew as often as asked.
      await start(t, PanelKind.look);
      await press(t, find.text('Auto'));
      await press(t, find.text('Auto'));
      expect(e.made('auto_look'), hasLength(2));
      await t.pump(const Duration(seconds: 1));
    });

    testWidgets('no mount is chosen while none is hidden, and it can be shown again', (t) async {
      await start(t, PanelKind.effects);
      await Scrollable.ensureVisible(t.element(find.text('Tripod')), alignment: 0.4);
      await t.pump();
      expect(lit('Tripod'), findsNothing);
      await press(t, find.text('Tripod'));
      expect(fx()['patch_below'], 14);
      expect(lit('Tripod'), findsOneWidget);
      final off = find.descendant(of: find.ancestor(of: find.text('Tripod'), matching: find.byType(Choice<String>)), matching: find.text('Off'));
      await press(t, off);
      expect(num_(fx()['patch_below']), 0);
      expect(lit('Tripod'), findsNothing);
    });

    testWidgets('a picture of one\'s own is not taken for the app\'s logo', (t) async {
      (e.edit['fx'] as Map)
        ..['patch_below'] = 30.0
        ..['mount_fill'] = 'patch'
        ..['mount_picture'] = 'D:/mine/logo.png';
      await start(t, PanelKind.effects);
      expect(find.text('The app logo.'), findsNothing);
      expect(find.text('logo.png'), findsOneWidget);
    });
  });

  group('Light and Steady', () {
    testWidgets('on flat photos the measured band is a part of the picture, not of a ball', (t) async {
      e.photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0};
      (e.edit['light'] as Map)['preset'] = 'custom';
      await start(t, PanelKind.light);
      expect(find.text('Road trip'), findsNothing);
      // 2 degrees below the middle of 180 is 51% down, 60 below is 83%.
      expect(find.textContaining('From 51% to 83%'), findsOneWidget);
      expect(find.textContaining('°'), findsNothing);
      await t.pumpWidget(const SizedBox());

      e.photos = {};
      await start(t, PanelKind.light);
      expect(find.text('Road trip'), findsOneWidget);
      expect(find.textContaining('60° down'), findsOneWidget);
    });

    testWidgets('the trail is explained while it is shown', (t) async {
      await start(t, PanelKind.steady);
      expect(find.textContaining('ten times larger'), findsNothing);
      await press(t, find.text('Show the correction on the picture'));
      expect(find.textContaining('ten times larger'), findsOneWidget);
    });
  });

  group('Compare', () {
    testWidgets('it takes the photo at the playhead, wherever that went since', (t) async {
      final s = await start(t, PanelKind.compare);
      await playhead(t, s, 60);
      await press(t, find.text('Two photos'));
      expect((e.made('compare').last['how'] as Map)['with'], 60);
    });

    testWidgets('a picture of the night goes away when the section changes', (t) async {
      await start(t, PanelKind.compare);
      await press(t, find.text('Whole sky over time'));
      expect(find.textContaining('Click to go there.'), findsOneWidget);
      e.edit['section'] = [20, 80];
      await changed(t);
      expect(find.textContaining('Click to go there.'), findsNothing);
    });

    testWidgets('what After has is said in the words of the panels', (t) async {
      (e.edit['light'] as Map)['preset'] = 'road_trip';
      e.edit['look'] = {...e.edit['look'] as Json, 'lut': 'D:/a.cube', 'lut_amount': 1.0};
      (e.edit['fx'] as Map)
        ..['mount_outline'] = [
          [0.0, 10.0],
          [90.0, 10.0],
          [180.0, 10.0],
        ]
        ..['info'] = ['photo'];
      await start(t, PanelKind.compare);
      await press(t, find.text('Before and after'));
      for (final has in ['Light: Road trip', 'Colour table', 'Mount hidden', 'Clock and text']) {
        expect(find.text(has), findsOneWidget, reason: has);
      }
      expect(find.textContaining('at the bottom'), findsOneWidget);
    });
  });

  testWidgets('gaps have the same names in the panel, the manager and the gap window', (t) async {
    await start(t, PanelKind.photos);
    await press(t, find.text('Choose per gap'));
    final manager = find.byType(PhotoManager);
    for (final name in ['Auto', 'Blend', 'Motion']) {
      expect(find.descendant(of: manager, matching: find.text(name)), findsOneWidget, reason: name);
    }
    await t.tap(find.descendant(of: manager, matching: find.text('Compare')));
    await t.pumpAndSettle();
    // The one in use may be marked.
    expect(find.descendant(of: find.byType(GapExplorer), matching: find.textContaining(RegExp('^Blend'))), findsOneWidget);
    expect(find.textContaining('Fade'), findsNothing);
  });

  group('Sliders', () {
    testWidgets('the number beside a slider can be typed, and set back to normal', (t) async {
      await start(t, PanelKind.move);
      expect(find.bySemanticsLabel(RegExp('^Back to normal')), findsNothing);
      await press(t, find.text('80°'));
      await t.pumpAndSettle();
      await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), '65');
      await t.tap(find.text('Set'));
      await t.pumpAndSettle();
      expect(num_((e.edit['view'] as Map)['fov']), 65);
      expect(e.made('settle'), hasLength(1));
      // Below zero where the slider goes there, and never past its ends.
      await press(t, find.text('10°'));
      await t.pumpAndSettle();
      await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), '-500');
      await t.tap(find.text('Set'));
      await t.pumpAndSettle();
      expect(num_((e.edit['view'] as Map)['pitch']), -180);
      await press(t, find.bySemanticsLabel('Back to normal: Zoom'));
      expect(num_((e.edit['view'] as Map)['fov']), 80);
      expect(find.bySemanticsLabel('Back to normal: Zoom'), findsNothing);
    });

    testWidgets('a typed number means what is written beside the slider', (t) async {
      await start(t, PanelKind.look);
      Future<void> type(String shown, String text) async {
        await press(t, find.text(shown).first);
        await t.pumpAndSettle();
        await t.enterText(find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField)), text);
        await t.tap(find.text('Set'));
        await t.pumpAndSettle();
      }

      await type('+0.0 stops', '1.25');
      expect(num_((e.edit['look'] as Map)['exposure']), 1.25);
      await type('+0', '-35');
      expect(num_((e.edit['look'] as Map)['contrast']), closeTo(-0.35, 1e-9));
      await t.pump(const Duration(seconds: 1));
    });

    testWidgets('holding an arrow key is one step to undo, and none at the end', (t) async {
      var (v, moved, ended) = (0.0, 0, 0);
      Future<void> show(double from) => t.pumpWidget(
        MaterialApp(
          key: ValueKey(v = from),
          home: StatefulBuilder(
            builder: (_, set) => Dial(
              label: 'Warmth',
              value: v,
              onChanged: (x) => set(() {
                v = x;
                moved++;
              }),
              onEnd: () => ended++,
            ),
          ),
        ),
      );
      await show(0);
      await t.sendKeyEvent(LogicalKeyboardKey.tab);
      await t.sendKeyDownEvent(LogicalKeyboardKey.arrowRight);
      await t.pump();
      for (var i = 0; i < 3; i++) {
        await t.sendKeyRepeatEvent(LogicalKeyboardKey.arrowRight);
        await t.pump();
      }
      expect((moved, ended), (4, 0));
      await t.sendKeyUpEvent(LogicalKeyboardKey.arrowRight);
      expect((moved, ended), (4, 1));
      expect(v, closeTo(0.08, 1e-9));
      await show(0.98);
      await t.sendKeyEvent(LogicalKeyboardKey.tab);
      (moved, ended) = (0, 0);
      for (var i = 0; i < 3; i++) {
        await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
        await t.pump();
      }
      expect((moved, ended), (1, 1), reason: 'at its end there is nowhere to go');
    });
  });

  testWidgets('the table of keyframes and the panels fit with everything in them', (t) async {
    e.edit['keys'] = <Json>[key(10), key(50)];
    for (final size in const [Size(1480, 940), Size(820, 620)]) {
      await start(t, PanelKind.move, size: size);
      await press(t, find.text('Edit all'));
      await t.pumpAndSettle();
      expect(find.byType(KeysEditor), findsOneWidget);
      final x = t.takeException();
      expect(x, isNull, reason: '$size ${x is FlutterError ? x.toStringDeep() : ''}');
      await t.pumpWidget(const SizedBox());
    }
  });
}
