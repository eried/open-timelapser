/// Cards, files and the place where projects live, as each system has them.
library;

import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/main.dart';
import 'package:path/path.dart' as p;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  test('Linux tells .mp4 from .MP4, and cameras write capitals', () {
    expect(endingsFor(const ['mp4', 'osv'], linux: true), ['mp4', 'MP4', 'osv', 'OSV']);
    expect(endingsFor(const ['mp4', 'osv'], linux: false), ['mp4', 'osv']);
  });

  test('the file manager gets the file apart from what to do with it, or it opens another folder', () {
    expect(selectIn(r'C:/v\First night 9-16.mp4'), ['/select,', r'C:\v\First night 9-16.mp4']);
  });

  test('without the media parts of Windows it says so, not that the app is broken', () {
    expect(whyNotOpened(mediaThere: false), contains('Media Feature Pack'));
    expect(whyNotOpened(mediaThere: true), contains('Install the app again'));
  });

  test('Windows says which drives there are', () {
    expect(letters() & 1 << 2, isNot(0), reason: 'C:');
    // The system's own drive holds no card.
    expect(drivesAt(1 << 2), isEmpty);
    final d = drivesAt(1 << 3).single;
    expect((d.name, d.path), ('Camera on D:', 'D:/DCIM'));
  }, skip: !Platform.isWindows);

  group('drives', () {
    /// How long each folder takes to answer, and what it says. One without an answer is not there.
    late Map<String, (Duration, bool)> answers;
    late List<String> asked;
    late List<Drive> at;

    setUp(() {
      answers = {};
      asked = [];
      at = [];
      placesForCards = () async => at;
      folderIsThere = (f) async {
        asked.add(f);
        final (wait, there) = answers[f] ?? (Duration.zero, false);
        await Future<void>.delayed(wait);
        return there;
      };
      addTearDown(() {
        placesForCards = () async => const [];
        folderIsThere = (_) async => false;
      });
    });

    testWidgets('one that is away holds nothing up', (t) async {
      at = const [Drive('Camera on X:', 'X:/DCIM'), Drive('Camera on Y:', 'Y:/DCIM')];
      answers = {'X:/DCIM': (const Duration(seconds: 25), true), 'Y:/DCIM': (Duration.zero, true)};
      await begin(t, e, open: false);
      expect(find.text('Open folder'), findsOneWidget);
      await t.pump(const Duration(milliseconds: 1100));
      expect(find.text('Camera on Y:'), findsOneWidget);
      expect(find.text('Camera on X:'), findsNothing);
      // Nor is it asked again while it thinks.
      await t.pump(const Duration(seconds: 3));
      await t.pump(const Duration(seconds: 3));
      expect(asked.where((f) => f == 'X:/DCIM'), hasLength(1));
      await t.pump(const Duration(seconds: 20));
      await t.pump(const Duration(seconds: 3));
      await t.pump();
      expect(find.text('Camera on X:'), findsOneWidget);
    });

    testWidgets('a card put in while the start screen is open shows up by itself', (t) async {
      await begin(t, e, open: false);
      expect(find.textContaining('Camera on'), findsNothing);
      at = const [Drive('Camera on E:', 'E:/DCIM'), Drive('Camera on D:', 'D:/DCIM')];
      answers = {'E:/DCIM': (Duration.zero, true)};
      await t.pump(const Duration(seconds: 4));
      await t.pump();
      expect(find.text('Camera on E:'), findsOneWidget);
      // A drive that stays is not asked for ever, which could keep a disk awake.
      for (var i = 0; i < 20; i++) {
        await t.pump(const Duration(seconds: 3));
      }
      expect(asked.where((f) => f == 'E:/DCIM'), hasLength(1));
      expect(asked.where((f) => f == 'D:/DCIM'), hasLength(5));
      at = const [];
      await t.pump(const Duration(seconds: 4));
      await t.pump();
      expect(find.textContaining('Camera on'), findsNothing);
      // Back from another window, all are looked at anew.
      at = const [Drive('Camera on D:', 'D:/DCIM')];
      for (var i = 0; i < 20; i++) {
        await t.pump(const Duration(seconds: 3));
      }
      answers = {'D:/DCIM': (Duration.zero, true)};
      for (final s in const [AppLifecycleState.inactive, AppLifecycleState.resumed]) {
        t.binding.handleAppLifecycleStateChanged(s);
      }
      await t.pump(const Duration(milliseconds: 10));
      await t.pump(const Duration(milliseconds: 10));
      expect(find.text('Camera on D:'), findsOneWidget);
    });

    testWidgets('a card reader keeps its letter, so its card is looked for each time', (t) async {
      at = const [Drive('Camera on F:', 'F:/DCIM', changes: true)];
      await begin(t, e, open: false);
      answers = {'F:/DCIM': (Duration.zero, true)};
      await t.pump(const Duration(seconds: 4));
      await t.pump();
      expect(find.text('Camera on F:'), findsOneWidget);
    });
  });

  group('the Store version', () {
    late Directory dir;
    setUp(() => dir = Directory.systemTemp.createTempSync('otl'));
    tearDown(() => dir.deleteSync(recursive: true));

    test('takes the edits made before along, once', () {
      final (from, to) = (p.join(dir.path, 'old'), p.join(dir.path, 'new'));
      void put(String path, String text) => File(p.join(from, path))
        ..createSync(recursive: true)
        ..writeAsStringSync(text);
      put('settings.json', '{"colours":"day"}');
      put('projects/a/project.json', '{"name":"First night"}');
      for (var i = 0; i < 100; i++) {
        put('projects/a/cache/t${'$i'.padLeft(5, '0')}.jpg', '$i');
        put('projects/a/cache/p${'$i'.padLeft(5, '0')}.jpg', 'large');
      }
      put('projects/a/cache/first-1234abcd.jpg', 'first');
      put('projects/b/cache/t00000.jpg', 'no edit');
      put('photos/2026/a.jpg', 'photo');
      String read(String path) => File(p.join(to, path)).readAsStringSync();
      bool there(String path) => FileSystemEntity.typeSync(p.join(to, path)) != FileSystemEntityType.notFound;

      bringOver(from, to);
      expect(read('projects/a/project.json'), '{"name":"First night"}');
      expect(read('settings.json'), '{"colours":"day"}');
      // The list of projects shows eight small pictures across the night, and the one it opens with.
      expect([for (final f in Directory(p.join(to, 'projects/a/cache')).listSync()) p.basename(f.path)]..sort(), [
        'first-1234abcd.jpg', 't00000.jpg', 't00014.jpg', 't00028.jpg', 't00042.jpg', 't00050.jpg', 't00056.jpg', 't00070.jpg', 't00084.jpg', 't00099.jpg', //
      ]);
      // Photos and large previews stay where they are, and so does all of the old library.
      expect(there('photos'), isFalse);
      expect(there('projects/b'), isFalse);
      expect(File(p.join(from, 'projects/a/project.json')).existsSync(), isTrue);

      // What was made since is never touched again.
      File(p.join(to, 'projects/a/project.json')).writeAsStringSync('{"name":"Changed"}');
      put('projects/c/project.json', '{}');
      bringOver(from, to);
      expect(read('projects/a/project.json'), '{"name":"Changed"}');
      expect(there('projects/c'), isFalse);
    });

    test('without an old library there is nothing to take', () {
      bringOver(p.join(dir.path, 'old'), p.join(dir.path, 'new'));
      expect(Directory(p.join(dir.path, 'new')).existsSync(), isFalse);
    });
  });
}
