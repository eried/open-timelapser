/// The editor: picture on top, lanes below, one panel at the side.
library;

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'manager.dart';
import 'export_sheet.dart';
import 'panels.dart';
import 'phone_sheet.dart';
import 'preview.dart';
import 'session.dart';
import 'style.dart';
import 'timeline.dart';

class Editor extends StatefulWidget {
  const Editor(this.session, {super.key});
  final Session session;
  @override
  State<Editor> createState() => _EditorState();
}

class _EditorState extends State<Editor> {
  PanelKind? _panel = PanelKind.photos;
  Session get s => widget.session;

  void _export() => showDialog<void>(context: context, builder: (_) => ExportSheet(s));

  Map<ShortcutActivator, VoidCallback> get _keys {
    void jump(int by) => s.seekPhoto((s.status.value.photo.round() + by).clamp(0, (s.model?.count ?? 1) - 1).toDouble());
    return {
      const SingleActivator(LogicalKeyboardKey.space): s.togglePlay,
      const SingleActivator(LogicalKeyboardKey.keyM): () => s.showManager(!s.managerOpen),
      const SingleActivator(LogicalKeyboardKey.keyR): () {
        // Recording belongs to camera moves, so their panel opens.
        if (_panel != PanelKind.move) setState(() => _panel = PanelKind.move);
        s.toggleRecord();
      },
      const SingleActivator(LogicalKeyboardKey.keyK): () => s.run('key_here'),
      const SingleActivator(LogicalKeyboardKey.keyX): _toggleHere,
      const SingleActivator(LogicalKeyboardKey.escape): s.stopLooking,
      const SingleActivator(LogicalKeyboardKey.arrowLeft): () => jump(-1),
      const SingleActivator(LogicalKeyboardKey.arrowRight): () => jump(1),
      const SingleActivator(LogicalKeyboardKey.arrowLeft, shift: true): () => jump(-10),
      const SingleActivator(LogicalKeyboardKey.arrowRight, shift: true): () => jump(10),
      const SingleActivator(LogicalKeyboardKey.home): () => s.seekPhoto(s.model!.from.toDouble()),
      for (final c in [true, false]) ...{
        SingleActivator(LogicalKeyboardKey.keyZ, control: c, meta: !c): () => s.run('undo'),
        SingleActivator(LogicalKeyboardKey.keyY, control: c, meta: !c): () => s.run('redo'),
        SingleActivator(LogicalKeyboardKey.keyZ, control: c, meta: !c, shift: true): () => s.run('redo'),
        SingleActivator(LogicalKeyboardKey.keyE, control: c, meta: !c): _export,
      },
    };
  }

  void _toggleHere() {
    final i = s.status.value.photo.round();
    s.decide(i, !s.used(i));
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    final typing = FocusManager.instance.primaryFocus?.context?.findAncestorWidgetOfExactType<EditableText>() != null;
    if (typing || e is KeyUpEvent) return KeyEventResult.ignored;
    for (final k in _keys.entries) {
      if (k.key.accepts(e, HardwareKeyboard.instance)) {
        k.value();
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    return Focus(
      autofocus: true,
      onKeyEvent: _key,
      child: ListenableBuilder(
        listenable: s,
        builder: (context, _) {
          final m = s.model;
          if (m == null) return const SizedBox();
          return LayoutBuilder(
            builder: (context, c) {
              final narrow = c.maxWidth < 820;
              final panel = _panel == null ? null : SidePanel(s, _panel!, key: ValueKey(_panel));
              final picture = Column(
                children: [
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(12, 12, 12, 6),
                      child: m.problem == null || m.duration > 0
                          ? Preview(s)
                          : Center(
                              child: Text(m.problem!, style: TextStyle(color: Tone.fog)),
                            ),
                    ),
                  ),
                  LayoutBuilder(builder: (_, c) => Transport(s, narrow: c.maxWidth < 660)),
                ],
              );
              return Column(
                children: [
                  _TopBar(s, _export, narrow: narrow),
                  if (s.cardGone) const _Band(Icons.sd_card_alert_outlined, 'The card is gone. Copying goes on when it is back.'),
                  const Divider(height: 1),
                  Expanded(
                    child: narrow
                        ? Column(
                            children: [
                              Expanded(flex: 3, child: picture),
                              _rail(Axis.horizontal),
                              if (s.managerOpen)
                                Expanded(flex: 3, child: PhotoManager(s))
                              else if (panel != null)
                                Expanded(
                                  flex: 2,
                                  child: ColoredBox(color: Tone.slate, child: panel),
                                ),
                            ],
                          )
                        : Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Expanded(child: picture),
                              if (s.managerOpen) SizedBox(width: (c.maxWidth * 0.34).clamp(360.0, 640.0), child: PhotoManager(s)),
                              // On smaller windows the manager takes the panel's place, so the picture keeps its room.
                              if (panel != null && !(s.managerOpen && c.maxWidth < 1250))
                                SizedBox(
                                  width: 312,
                                  child: ColoredBox(color: Tone.slate, child: panel),
                                ),
                              _rail(Axis.vertical),
                            ],
                          ),
                  ),
                  const Divider(height: 1),
                  ColoredBox(color: Tone.slate, child: TimelineView(s)),
                ],
              );
            },
          );
        },
      ),
    );
  }

  Widget _rail(Axis axis) {
    final comparing = s.compare['mode'] != 'off';
    final items = [
      for (final k in PanelKind.values)
        Semantics(
          button: true,
          selected: k == _panel,
          label: k.label,
          excludeSemantics: true,
          child: InkWell(
            onTap: () => setState(() => _panel = _panel == k ? null : k),
            child: Container(
              width: 68,
              height: 52,
              decoration: BoxDecoration(color: k == _panel ? Tone.slate : null),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Badge(
                    isLabelVisible: (k == PanelKind.photos && s.model!.review.isNotEmpty) || (k == PanelKind.compare && comparing),
                    smallSize: 7,
                    backgroundColor: Tone.lamp,
                    textColor: onLamp,
                    label: k == PanelKind.photos ? Text('${s.model!.review.length}') : null,
                    child: Container(
                      width: 40,
                      height: 24,
                      decoration: BoxDecoration(color: k == _panel ? Tone.lamp.withValues(alpha: 0.18) : null, borderRadius: BorderRadius.circular(12)),
                      child: Icon(k == _panel ? k.open : k.icon, size: 19, color: k == _panel || (k == PanelKind.compare && comparing) ? Tone.lamp : Tone.fog),
                    ),
                  ),
                  const SizedBox(height: 3),
                  Text(k.label, style: TextStyle(fontSize: 11, color: k == _panel ? Tone.snow : Tone.fog)),
                ],
              ),
            ),
          ),
        ),
    ];
    return SingleChildScrollView(
      scrollDirection: axis,
      child: axis == Axis.vertical ? Column(children: items) : Row(children: items),
    );
  }
}

class _Band extends StatelessWidget {
  const _Band(this.icon, this.text);
  final IconData icon;
  final String text;
  @override
  Widget build(BuildContext context) => Container(
    color: Tone.ridge,
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
    child: Row(
      children: [
        Icon(icon, size: 16, color: Tone.lamp),
        const SizedBox(width: 10),
        Expanded(child: Text(text, style: const TextStyle(fontSize: 13))),
      ],
    ),
  );
}

/// Shapes offered at the top. The value is projection and aspect.
const shapes = <String, (String, double)>{
  '9:16': ('flat', 9 / 16),
  '4:5': ('flat', 4 / 5),
  '1:1': ('flat', 1),
  '16:9': ('flat', 16 / 9),
  'Wide lens': ('wide', 9 / 16),
  'Tiny planet': ('planet', 1),
  'Full 360': ('full', 2),
};

String shapeOf(Json view) {
  final p = view['projection'] as String;
  if (p != 'flat') return shapes.entries.firstWhere((e) => e.value.$1 == p).key;
  final a = num_(view['aspect']);
  return shapes.entries.where((e) => e.value.$1 == 'flat').reduce((x, y) => (x.value.$2 - a).abs() <= (y.value.$2 - a).abs() ? x : y).key;
}

class _TopBar extends StatelessWidget {
  const _TopBar(this.s, this.onExport, {required this.narrow});
  final Session s;
  final VoidCallback onExport;
  final bool narrow;

  Future<void> _rename(BuildContext context) async {
    final c = TextEditingController(text: s.model!.name);
    final name = await showDialog<String>(
      context: context,
      builder: (d) => AlertDialog(
        title: const Text('Project name'),
        content: TextField(controller: c, autofocus: true, onSubmitted: (v) => Navigator.pop(d, v)),
        actions: [
          TextButton(onPressed: () => Navigator.pop(d), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(d, c.text), child: const Text('Rename')),
        ],
      ),
    );
    if (name != null && name.trim().isNotEmpty) s.edit({'name': name.trim()});
  }

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    final shape = shapeOf(m.view);
    return SizedBox(
      height: 48,
      child: Row(
        children: [
          const SizedBox(width: 6),
          IconButton(tooltip: 'All projects', onPressed: s.closeProject, icon: const Icon(Icons.arrow_back, size: 20)),
          Expanded(
            child: Row(
              children: [
                Flexible(
                  child: InkWell(
                    onTap: () => _rename(context),
                    child: Padding(
                      padding: const EdgeInsets.all(6),
                      child: Text(
                        m.name,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 10),
                if (s.working != null) ...[
                  const SizedBox.square(dimension: 12, child: CircularProgressIndicator(strokeWidth: 1.6)),
                  const SizedBox(width: 8),
                  Flexible(
                    child: Text(s.working!, style: quiet.merge(digits), overflow: TextOverflow.ellipsis),
                  ),
                ] else if (!narrow)
                  Text('${m.count} photos', style: quiet),
              ],
            ),
          ),
          ValueListenableBuilder(
            valueListenable: s.pad,
            builder: (context, name, _) => name == null
                ? const SizedBox()
                : Tooltip(
                    message: '$name\n${padGuide.map((g) => '${g.$1}: ${g.$2}').join('\n')}',
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      child: Icon(Icons.sports_esports, size: 20, color: Tone.lamp, semanticLabel: 'Controller connected: $name'),
                    ),
                  ),
          ),
          if (!narrow) const PaletteButton(),
          IconButton(tooltip: 'Undo (Ctrl+Z)', onPressed: m.raw['undo'] == true ? () => s.run('undo') : null, icon: const Icon(Icons.undo, size: 19)),
          IconButton(tooltip: 'Redo (Ctrl+Y)', onPressed: m.raw['redo'] == true ? () => s.run('redo') : null, icon: const Icon(Icons.redo, size: 19)),
          const SizedBox(width: 8),
          if (!narrow)
            ValueListenableBuilder(
              valueListenable: s.phone,
              builder: (context, linked, _) => IconButton(
                tooltip: linked ? 'Phone connected' : 'Steer with your phone',
                onPressed: () => showDialog<void>(context: context, builder: (_) => PhoneSheet(s)),
                icon: Icon(Icons.phone_android, size: 19, color: linked ? Tone.lamp : null),
              ),
            ),
          PopupMenuButton<String>(
            tooltip: 'Shape of the video',
            initialValue: shape,
            onSelected: (k) {
              final (p, a) = shapes[k]!;
              s.edit({
                'view': {'projection': p, if (p == 'flat') 'aspect': a},
              });
            },
            itemBuilder: (_) => [
              for (final k in shapes.keys)
                if (m.is360 || shapes[k]!.$1 == 'flat') PopupMenuItem(value: k, height: 38, child: Text(k)),
            ],
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
              child: Row(
                children: [
                  Icon(Icons.crop, size: 16, color: Tone.fog),
                  const SizedBox(width: 6),
                  Text(shape, style: const TextStyle(fontSize: 13)),
                  Icon(Icons.arrow_drop_down, size: 18, color: Tone.fog),
                ],
              ),
            ),
          ),
          const SizedBox(width: 6),
          FilledButton(onPressed: m.busy ? null : onExport, child: const Text('Export')),
          const SizedBox(width: 12),
        ],
      ),
    );
  }
}

/// Play, record and the live speed.
class Transport extends StatelessWidget {
  const Transport(this.s, {super.key, this.narrow = false});
  final Session s;
  final bool narrow;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder(
      valueListenable: s.status,
      builder: (context, st, _) {
        return Padding(
          padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
          child: Row(
            children: [
              IconButton.filledTonal(
                tooltip: st.playing ? 'Pause (Space)' : 'Play (Space)',
                style: IconButton.styleFrom(backgroundColor: Tone.ridge, foregroundColor: Tone.snow),
                onPressed: s.togglePlay,
                icon: Icon(st.playing ? Icons.pause : Icons.play_arrow),
              ),
              const SizedBox(width: 10),
              Text(narrow ? clock(st.t) : '${clock(st.t)} / ${clock(st.duration)}', style: digits.copyWith(fontSize: 13)),
              if (!narrow) ...[const SizedBox(width: 12), Text('photo ${st.photo.round() + 1}', style: quiet.merge(digits))],
              if (!narrow) const Spacer(),
              if (!narrow) Text('Speed', style: quiet),
              if (narrow) Expanded(child: RateSlider(st.rate, s.setRate)) else SizedBox(width: 190, child: RateSlider(st.rate, s.setRate)),
              SizedBox(width: 44, child: Text(times(st.rate), style: digits.copyWith(fontSize: 13))),
              // While recording, stopping is always at hand.
              if (st.recording) ...[
                const SizedBox(width: 8),
                FilledButton.icon(
                  style: FilledButton.styleFrom(backgroundColor: Tone.snow, foregroundColor: Tone.dusk),
                  onPressed: s.toggleRecord,
                  icon: const Icon(Icons.stop, size: 18),
                  label: const Text('Stop'),
                ),
              ],
            ],
          ),
        );
      },
    );
  }
}

/// 0.25x to 4x, even steps per doubling, sticky at 1x.
class RateSlider extends StatelessWidget {
  const RateSlider(this.rate, this.onChanged, {super.key});
  final double rate;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) => SpokenSlider(
    label: 'Playback speed, also while recording',
    min: -2,
    max: 2,
    value: log2(rate).clamp(-2, 2),
    show: (v) => times(exp2(v)),
    onChanged: (v) => onChanged(v.abs() < 0.07 ? 1 : exp2(v)),
  );
}

/// Shows notices from anywhere in the app at the bottom of the window.
class Notices extends StatefulWidget {
  const Notices(this.notice, {super.key, required this.child});
  final ValueNotifier<String?> notice;
  final Widget child;
  @override
  State<Notices> createState() => _NoticesState();
}

class _NoticesState extends State<Notices> {
  @override
  void initState() {
    super.initState();
    widget.notice.addListener(_show);
  }

  @override
  void dispose() {
    widget.notice.removeListener(_show);
    super.dispose();
  }

  void _show() {
    final text = widget.notice.value;
    if (text == null) return;
    scheduleMicrotask(() {
      if (!mounted || widget.notice.value == null) return;
      widget.notice.value = null;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text(text), width: 460, duration: const Duration(seconds: 6)));
    });
    if (kDebugMode) debugPrint(text);
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
