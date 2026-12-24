/// What is steered from outside the window reaches it, and what is not meant for it stays out.
library;

import 'dart:ui' show AppLifecycleState;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> start(WidgetTester t, {Size size = const Size(1480, 940)}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    e.calls.clear();
  }

  Future<void> frames(WidgetTester t, int n) async {
    for (var i = 0; i < n; i++) {
      await t.pump(const Duration(milliseconds: 16));
    }
  }

  testWidgets('a phone or a controller wakes a window at rest', (t) async {
    await start(t);
    await frames(t, 100);
    var n = e.ticks;
    await frames(t, 20);
    expect(e.ticks, n, reason: 'with nothing going on it asks for no pictures');
    e.emit({'event': 'awake'});
    await frames(t, 20);
    expect(e.ticks, greaterThan(n + 15));
    // Whatever the screen, it goes on long enough for a slow picture to come.
    n = e.ticks;
    for (var i = 0; i < 100; i++) {
      await t.pump(const Duration(milliseconds: 4));
    }
    expect(e.ticks, greaterThan(n + 95));
  });

  testWidgets('a controller is not for the app while another program is in front', (t) async {
    await start(t);
    t.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    expect(e.made('pad').last['on'], false);
    t.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    expect(e.made('pad').last['on'], true);
  });

  testWidgets('on a phone the song asks for quiet, and stops when the headphones are pulled out', (t) async {
    onPhone = true;
    addTearDown(() => onPhone = false);
    const sound = MethodChannel('opentimelapser/sound');
    final told = <Object?>[];
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(sound, (c) async => told.add(c.arguments));
    addTearDown(() => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(sound, null));
    Future<void> hush() => t.binding.defaultBinaryMessenger.handlePlatformMessage(sound.name, sound.codec.encodeMethodCall(const MethodCall('hush')), (_) {});
    Future<void> now(int flags) async {
      e.now = Status(duration: 3.3, photo: 10, fov: 80, drawn: 1, flags: flags);
      e.emit({'event': 'edited'});
      await frames(t, 3);
    }

    await start(t, size: const Size(411, 890));
    await now(1);
    expect(told, isEmpty, reason: 'there is no song');
    await now(0);
    (e.edit['music'] as Map)['path'] = '/music/song.mp3';
    await now(1);
    expect(told, [true]);
    await hush();
    expect(e.made('play').last['on'], false);
    await now(0);
    expect(told, [true, false]);
    e.calls.clear();
    await hush();
    expect(e.made('play'), isEmpty, reason: 'it stood still already');
  });
}
