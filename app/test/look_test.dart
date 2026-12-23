/// Pictures of every screen in Night and Day colours, for a person to look at.
/// Runs only when OTL_SHOTS names a folder to write them to.
library;

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/point_card.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  final dir = Platform.environment['OTL_SHOTS'];
  if (dir == null) return;

  setUpAll(() async {
    final icons = File('${Platform.environment['FLUTTER_ROOT'] ?? r'D:\GitHub\flutter'}/bin/cache/artifacts/material_fonts/materialicons-regular.otf');
    await (FontLoader('MaterialIcons')..addFont(Future.value(ByteData.sublistView(icons.readAsBytesSync())))).load();
  });

  Future<void> shoot(WidgetTester t, String name) async {
    await t.pump(const Duration(milliseconds: 300));
    // The whole window, with the lists and dialogs over the page.
    final view = t.binding.renderViews.first;
    final img = await t.runAsync(() => (view.debugLayer! as OffsetLayer).toImage(Offset.zero & view.size));
    final png = await t.runAsync(() => img!.toByteData(format: ui.ImageByteFormat.png));
    File('$dir/$name.png').writeAsBytesSync(png!.buffer.asUint8List());
  }

  for (final p in Palette.values) {
    for (final (size, label) in const [(Size(1480, 940), 'desk'), (Size(412, 915), 'phone')]) {
      testWidgets('${p.name} $label', (t) async {
        palette.value = p;
        addTearDown(() => palette.value = Palette.night);
        onPhone = label == 'phone';
        addTearDown(() => onPhone = false);
        t.view.devicePixelRatio = 1;
        t.view.physicalSize = size;
        addTearDown(t.view.reset);
        final e = FakeEngine();
        e.edit['takes'] = <Json>[
          {'id': 1, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 20.0, 'to': 60.0, 'speed': 0.5},
        ];
        e.edit['speed'] = {
          'enabled': true,
          'steps': false,
          'points': [
            for (var i = 0; i < 22; i++) {'f': 4.0 + i * 3.5, 'speed': i.isEven ? 0.44 : 2.6},
            {'f': 90.0, 'speed': 1.0},
          ],
        };
        e.edit['music'] = {
          ...e.edit['music'] as Json,
          'path': '/music/song.oga',
          'follow': true,
          'beats': [for (var i = 0; i < 40; i++) i * 0.35],
          'loud': [for (var i = 0; i < 200; i++) ((i * 37) % 11) / 11],
          'wave': [for (var i = 0; i < 400; i++) i < 24 ? 0.004 : 0.15 + ((i * 37) % 11) / 20],
          'rise': [for (var i = 0; i < 400; i++) i > 24 && i % 7 == 0 ? 0.25 + ((i * 13) % 8) / 11 : ((i * 7) % 5) / 60],
          'beat': {...(e.edit['music'] as Json)['beat'] as Json, 'every': 2},
        };
        (e.edit['light'] as Map)['preset'] = 'custom';
        e.edit['keys'] = <Json>[
          {'f': 30.0, 'yaw': 12.0, 'pitch': 4.0, 'roll': 0.0, 'zoom': 0.4},
          {'f': 70.0, 'yaw': -20.0, 'pitch': 0.0, 'roll': 0.0, 'zoom': 0.0},
        ];
        (e.edit['fx'] as Map)['clock'] = true;
        (e.edit['fx'] as Map)['moon'] = true;
        await t.pumpWidget(App(e));
        await t.pump();
        await shoot(t, '${p.name}-$label-home');
        e.call('open', {'set': 'a'});
        await t.pump();
        await t.pump(const Duration(seconds: 1));
        await shoot(t, '${p.name}-$label-photos');
        for (final k in [PanelKind.steady, PanelKind.light, PanelKind.move, PanelKind.speed, PanelKind.effects, PanelKind.overlay, PanelKind.compare]) {
          final icon = find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon));
          await t.ensureVisible(icon.last);
          await t.tap(icon.last);
          await t.pump(const Duration(milliseconds: 300));
          if (k == PanelKind.compare) {
            await t.tap(find.text('Two photos'));
            await t.pump();
          }
          if (k == PanelKind.steady) {
            await t.ensureVisible(find.text('Show the correction on the picture'));
            await t.tap(find.text('Show the correction on the picture'));
            await t.pump();
          }
          if (k == PanelKind.speed) {
            await t.tap(find.byTooltip('Playback speed'));
            await shoot(t, '${p.name}-$label-rate');
            await t.tap(find.byTooltip('Playback speed'));
          }
          await shoot(t, '${p.name}-$label-${k.name}');
          if (label == 'phone' && (k == PanelKind.speed || k == PanelKind.move)) {
            final card = find.byType(k == PanelKind.speed ? PointCard : KeyCard);
            e.now = Status(duration: 3.3, photo: k == PanelKind.speed ? 25 : 30, fov: 80, drawn: 1);
            await t.pump(const Duration(milliseconds: 100));
            await Scrollable.ensureVisible(t.element(card));
            if (k == PanelKind.move) e.emit({'event': 'aligning', 'done': 21, 'total': 60});
            await t.pump(const Duration(milliseconds: 50));
            await shoot(t, '${p.name}-$label-card-${k.name}');
            if (k == PanelKind.speed) {
              for (final (tip, name) in const [('The photo it is on', 'open-photo'), ('Go to another point', 'open-point'), ('Delete', 'open-delete'), ('Shape of the video', 'open-shape')]) {
                await t.tap(find.byTooltip(tip));
                await t.pump();
                await t.pump(const Duration(milliseconds: 200));
                await shoot(t, '${p.name}-$label-$name');
                await t.tapAt(const Offset(4, 300));
                await t.pump(const Duration(milliseconds: 200));
                await t.pump(const Duration(milliseconds: 200));
              }
            }
          }
          if (k == PanelKind.speed) {
            await Scrollable.ensureVisible(t.element(find.byTooltip('How beats are found')), alignment: 0.1);
            await Scrollable.ensureVisible(t.element(find.byTooltip('What happens on the beat')), alignment: 0.4);
            await shoot(t, '${p.name}-$label-rhythm');
            await t.tap(find.byTooltip('What happens on the beat'));
            await t.pump();
            await t.pump(const Duration(milliseconds: 200));
            await shoot(t, '${p.name}-$label-patterns');
            await t.tapAt(const Offset(4, 300));
            await t.pump(const Duration(milliseconds: 300));
            await Scrollable.ensureVisible(t.element(find.byTooltip('How beats are found')), alignment: 0.1);
            await shoot(t, '${p.name}-$label-music');
            await Scrollable.ensureVisible(t.element(find.byType(SongStrip)));
            await shoot(t, '${p.name}-$label-song');
          }
        }
        await t.sendKeyEvent(LogicalKeyboardKey.keyM);
        await shoot(t, '${p.name}-$label-manager');
      });
    }
  }
}
