/// Nothing the user made is lost without a word.
library;

import 'dart:ui' show AppExitResponse;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show Icons;
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/main.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> start(WidgetTester t, {bool open = true}) async {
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

  testWidgets('a project that cannot be saved is asked about, not dropped', (t) async {
    await start(t);
    e.fail = 'The project could not be saved: the disk is full';
    await t.tap(find.byTooltip('All projects'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(Editor), findsOneWidget);
    expect(find.textContaining('the disk is full'), findsOneWidget);
    await t.tap(find.text('Close without saving'));
    await t.pumpAndSettle();
    expect(e.made('close').last['anyway'], true);
    expect(find.byType(Editor), findsNothing);
  });

  testWidgets('closing the app during an export asks first', (t) async {
    await start(t);
    e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 1, 'done': 10, 'total': 100, 'left': 9.0});
    await t.pump();
    var answer = t.binding.handleRequestAppExit();
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('A video is still being made.'), findsOneWidget);
    // Pressed again meanwhile, nothing piles up.
    expect(await t.binding.handleRequestAppExit(), AppExitResponse.cancel);
    await t.tap(find.text('Keep it open'));
    await t.pumpAndSettle();
    expect(await answer, AppExitResponse.cancel);
    expect(e.made('stop'), isEmpty);
    answer = t.binding.handleRequestAppExit();
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.text('Close anyway'));
    await t.pumpAndSettle();
    expect(await answer, AppExitResponse.exit);
    expect(e.made('stop'), hasLength(1));
  });

  testWidgets('with nothing to lose the app just closes', (t) async {
    await start(t);
    expect(await t.binding.handleRequestAppExit(), AppExitResponse.exit);
    expect(e.made('stop'), hasLength(1));
  });

  testWidgets('copying can go on without a card that stays away', (t) async {
    await start(t);
    e.emit({'event': 'card_gone'});
    await t.pump();
    await t.tap(find.text('Go on without it'));
    expect(e.made('without_card'), hasLength(1));
  });

  testWidgets('moving photos says how it went', (t) async {
    await start(t);
    e.emit({'event': 'moving', 'done': 300, 'total': 1232});
    await t.pump();
    expect(find.text('Clearing the card, 300 of 1232'), findsOneWidget);
    e.emit({'event': 'moved', 'moved': 1230, 'kept': 2, 'locked': 0, 'other': 2});
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.textContaining('1230 photos moved'), findsOneWidget);
    expect(find.textContaining('2 stayed on the card, because their copies are not the same'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('an edit that cannot be opened is listed and can be removed', (t) async {
    e.projects = [
      {'id': 'broken-1', 'name': 'broken-1', 'problem': 'the project file is damaged'},
    ];
    await start(t, open: false);
    expect(find.textContaining('the project file is damaged'), findsOneWidget);
    await t.tap(find.byIcon(Icons.close));
    await t.pumpAndSettle();
    await t.tap(find.text('Remove project').last);
    await t.pumpAndSettle();
    expect(e.made('delete_project').single['id'], 'broken-1');
  });

  testWidgets('copies go with a project only when that is ticked', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'name': 'Night one', 'thumb': 'nowhere.jpg', 'strip': <String>[], 'folder': '/library/photos/a', 'bytes': 16200000000, 'own': true},
    ];
    await start(t, open: false);
    Future<void> remove({required bool copies}) async {
      await t.tap(find.byIcon(Icons.close));
      await t.pumpAndSettle();
      if (copies) {
        expect(find.textContaining('gone for good.'), findsNothing);
        await t.tap(find.text('Also delete its photos, 16.2 GB'));
        await t.pumpAndSettle();
        expect(find.text('If they are nowhere else, they are gone for good.'), findsOneWidget);
      }
      await t.tap(find.text('Remove project').last);
      await t.pumpAndSettle();
    }

    await remove(copies: false);
    expect(e.made('delete_project').single.containsKey('copies'), false);
    await remove(copies: true);
    expect(e.made('delete_project').last['copies'], true);
  });

  testWidgets('a timelapse can get a second edit beside the first', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'name': 'Night one', 'thumb': 'nowhere.jpg', 'strip': <String>[]},
    ];
    await start(t, open: false);
    await t.tap(find.byIcon(Icons.copy_outlined));
    await t.pump();
    expect(e.made('duplicate_project').single['id'], 'a');
    expect(e.made('open'), isEmpty);
  });

  testWidgets('photos that only a second edit uses are not new', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'id': 'a-2', 'set': 'a', 'name': 'Night one 2', 'thumb': 'nowhere.jpg', 'strip': <String>[]},
    ];
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set()],
    });
    await t.pump();
    expect(find.text('Nothing new here'), findsOneWidget);
  });

  testWidgets('photos that are only out of reach are not called damaged', (t) async {
    e.unreadable = {3, 7};
    e.away = {7};
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('4  Damaged file'), findsOneWidget);
    expect(find.text('8  Not there'), findsOneWidget);
  });
}
