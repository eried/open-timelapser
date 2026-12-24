/// The keyboard: what keys do, where they are heard, and what the hints say about them.
library;

import 'dart:ui' show SemanticsAction;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/histogram.dart';
import 'package:opentimelapser/manager.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/session.dart' show num_;
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/timing_editor.dart' show NumberField;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> panel(WidgetTester t, PanelKind k) async {
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
    await t.pump(const Duration(milliseconds: 300));
  }

  testWidgets('keys work again after something was typed', (t) async {
    await begin(t, e);
    await panel(t, PanelKind.speed);
    final length = find.descendant(of: find.byType(NumberField), matching: find.byType(EditableText)).first;
    await t.enterText(length, '12');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pump();
    expect(e.edit['pace'], {'length': 12.0});
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.made('play'), hasLength(1));
    // Or when it is left by a click elsewhere.
    await t.tap(length);
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.keyK);
    expect(e.made('key_here'), isEmpty);
    await t.tap(find.text('Length of the video'), kind: PointerDeviceKind.mouse);
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.keyK);
    expect(e.made('key_here'), hasLength(1));
    // The fields of the Overlay panel leave by themselves.
    await panel(t, PanelKind.overlay);
    await t.enterText(find.byType(EditableText).first, 'Abisko');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    expect(e.edit['decisions'], {'10': false});
    // And once a window is closed.
    await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await t.sendKeyEvent(LogicalKeyboardKey.keyE);
    await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await t.pumpAndSettle();
    await t.tap(find.text('Cancel'));
    await t.pumpAndSettle();
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.made('play'), hasLength(2));
  });

  testWidgets('a key held down acts once, the arrows go on', (t) async {
    await begin(t, e);
    Future<void> hold(LogicalKeyboardKey k) async {
      await t.sendKeyDownEvent(k);
      for (var i = 0; i < 3; i++) {
        await t.sendKeyRepeatEvent(k);
      }
      await t.sendKeyUpEvent(k);
    }

    for (final (k, op) in [(LogicalKeyboardKey.keyR, 'record'), (LogicalKeyboardKey.space, 'play'), (LogicalKeyboardKey.keyK, 'key_here'), (LogicalKeyboardKey.keyX, 'edit')]) {
      await hold(k);
      expect(e.made(op), hasLength(1), reason: op);
    }
    await hold(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(PhotoManager), findsOneWidget);
    await hold(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    e.calls.clear();
    await hold(LogicalKeyboardKey.arrowRight);
    expect(e.made('seek_photo'), hasLength(4));
  });

  testWidgets('Escape and K leave a recording alone', (t) async {
    await begin(t, e);
    e.now = const Status(duration: 3.3, photo: 12, fov: 80, flags: 7, drawn: 2);
    sessionOf(t).poke();
    await t.pump(const Duration(milliseconds: 20));
    e.calls.clear();
    await t.sendKeyEvent(LogicalKeyboardKey.escape);
    await t.sendKeyEvent(LogicalKeyboardKey.keyK);
    expect(e.calls, isEmpty);
    e.now = const Status(duration: 3.3, photo: 12, fov: 80, flags: 4, drawn: 3);
    await t.pump(const Duration(milliseconds: 20));
    await t.sendKeyEvent(LogicalKeyboardKey.escape);
    expect(e.made('look'), hasLength(1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('plus is found on any keyboard, also where it needs Shift', (t) async {
    await begin(t, e);
    await t.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await t.sendKeyEvent(LogicalKeyboardKey.equal);
    await t.sendKeyEvent(LogicalKeyboardKey.add, physicalKey: PhysicalKeyboardKey.equal);
    await t.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    final fovs = [for (final l in e.made('look')) if (l['fov'] != null) num_(l['fov'])];
    expect(fovs.first, closeTo(64, 0.01));
    expect(fovs.last, closeTo(51.2, 0.01));
    await t.pump(const Duration(seconds: 1));
  });

  /// The panel whose button has the keyboard, if any.
  PanelKind? at() {
    final here = FocusManager.instance.primaryFocus?.context;
    if (here == null) return null;
    for (final k in PanelKind.values) {
      final inside = find.descendant(of: find.byElementPredicate((x) => x == here), matching: find.byIcon(k.icon));
      if (inside.evaluate().length == 1 && find.descendant(of: find.byElementPredicate((x) => x == here), matching: find.text(k.label)).evaluate().length == 1) return k;
    }
    return null;
  }

  testWidgets('every panel opens with the keyboard alone', (t) async {
    await begin(t, e);
    final seen = <PanelKind>{};
    for (var i = 0; i < 90 && !seen.contains(PanelKind.look); i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.tab);
      await t.pump();
      if (at() case final k?) seen.add(k);
    }
    expect(seen, containsAll([PanelKind.photos, PanelKind.steady, PanelKind.light, PanelKind.look]));
    await t.sendKeyEvent(LogicalKeyboardKey.enter);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(ColourHistogram), findsOneWidget);
    // Space is for what has the keyboard, and does not play the video then.
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(ColourHistogram), findsNothing);
    expect(e.made('play'), isEmpty);
    // A click elsewhere is not about it, so Space plays as ever.
    await t.tapAt(inLanes(t, 40, 40), kind: PointerDeviceKind.mouse);
    await t.pump(const Duration(milliseconds: 400));
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.made('play'), hasLength(1));
  });

  testWidgets('a screen reader can press the panels and knows the fields by name', (t) async {
    final handle = t.ensureSemantics();
    await begin(t, e);
    bool taps(String label) => t.getSemantics(find.bySemanticsLabel(label).last).getSemanticsData().hasAction(SemanticsAction.tap);
    for (final k in PanelKind.values) {
      expect(taps(k.label), isTrue, reason: k.label);
    }
    expect(taps('Zoom in'), isTrue);
    await panel(t, PanelKind.speed);
    final field = t.getSemantics(find.descendant(of: find.byType(NumberField).first, matching: find.byType(EditableText)));
    expect(field.label, contains('Length in seconds'));
    handle.dispose();
  });

  test('a Mac has its own signs for the keys', () {
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
    expect((shortcut('Z', ctrl: true), shortcut('Y', ctrl: true, mac: '⇧⌘Z'), shortcut('R'), ctrlKey), (' (⌘Z)', ' (⇧⌘Z)', ' (R)', '⌘'));
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    expect((shortcut('Z', ctrl: true), shortcut('Y', ctrl: true, mac: '⇧⌘Z'), shortcut('R'), ctrlKey), (' (Ctrl+Z)', ' (Ctrl+Y)', ' (R)', 'Ctrl'));
  });

  testWidgets('hints name the keys', (t) async {
    await begin(t, e);
    expect(find.byTooltip('Undo (Ctrl+Z)'), findsOneWidget);
    expect(find.byTooltip('Redo (Ctrl+Y)'), findsOneWidget);
    expect(find.byTooltip('Export (Ctrl+E)'), findsOneWidget);
    expect(find.byTooltip('Play (Space)'), findsOneWidget);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    expect(find.textContaining('Ctrl or Shift to pick several'), findsOneWidget);
  });
}
