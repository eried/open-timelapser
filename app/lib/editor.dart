/// The editor: picture on top, lanes below, one panel at the side.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'manager.dart';
import 'export_sheet.dart';
import 'panels.dart';
import 'phone_sheet.dart';
import 'preview.dart';
import 'session.dart';
import 'song_view.dart';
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

  /// Has the keyboard when nothing in the editor does, so keys are heard again once a field or a
  /// window is left. Tab goes on to what is outside, such as the button of a notice.
  final _keyboard = FocusScopeNode(debugLabel: 'editor', traversalEdgeBehavior: TraversalEdgeBehavior.parentScope);

  /// Whether there is room for the photo manager beside a panel.
  bool _both = false;
  bool get _hidden => s.managerOpen && !_both;

  @override
  void initState() {
    super.initState();
    s.panelAsked.addListener(_asked);
    s.unsaved.addListener(_unsaved);
  }

  @override
  void dispose() {
    s.panelAsked.removeListener(_asked);
    s.unsaved.removeListener(_unsaved);
    _keyboard.dispose();
    super.dispose();
  }

  /// Opens a panel. Without room for both, the photo manager makes way for it.
  void _show(PanelKind k) {
    if (_hidden) s.showManager(false);
    setState(() => _panel = k);
  }

  void _asked() {
    final name = s.panelAsked.value;
    if (name == null) return;
    s.panelAsked.value = null;
    _show(PanelKind.values.byName(name));
  }

  /// The project stays open when it can't be saved, until its user says otherwise.
  Future<void> _unsaved() async {
    final why = s.unsaved.value;
    if (why == null || !mounted) return;
    s.unsaved.value = null;
    final again = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Your last changes are not saved'),
        content: Text(why),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Close without saving')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Try again')),
        ],
      ),
    );
    if (again != null) s.closeProject(anyway: !again);
  }

  void _export() => showDialog<void>(context: context, builder: (_) => ExportSheet(s));

  Map<ShortcutActivator, VoidCallback> get _keys {
    void jump(int by, [int rows = 0]) {
      if (s.managerOpen && (s.managerWalk?.call(by, rows) ?? false) || by == 0) return;
      s.seekPhoto((s.status.value.photo.round() + by).clamp(0, (s.model?.count ?? 1) - 1).toDouble());
    }

    // These drop the view, and the rest of a recording would go on from where it was before.
    void unlessRecording(VoidCallback f) {
      if (!s.status.value.recording) f();
    }

    return {
      const SingleActivator(LogicalKeyboardKey.space): s.togglePlay,
      const SingleActivator(LogicalKeyboardKey.keyM): () => s.showManager(!s.managerOpen),
      // On many keyboards the plus needs Shift.
      for (final shift in [false, true])
        for (final k in [LogicalKeyboardKey.equal, LogicalKeyboardKey.add]) SingleActivator(k, shift: shift): () => s.zoomBy(1 / 1.25),
      const SingleActivator(LogicalKeyboardKey.numpadAdd): () => s.zoomBy(1 / 1.25),
      const SingleActivator(LogicalKeyboardKey.minus): () => s.zoomBy(1.25),
      const SingleActivator(LogicalKeyboardKey.numpadSubtract): () => s.zoomBy(1.25),
      const SingleActivator(LogicalKeyboardKey.keyR): () {
        // Recording belongs to camera moves, so their panel opens.
        if (_panel != PanelKind.move || _hidden) _show(PanelKind.move);
        s.toggleRecord();
      },
      const SingleActivator(LogicalKeyboardKey.keyK): () => unlessRecording(() => s.run('key_here')),
      const SingleActivator(LogicalKeyboardKey.keyX): _toggleHere,
      const SingleActivator(LogicalKeyboardKey.escape): () => unlessRecording(s.stopLooking),
      const SingleActivator(LogicalKeyboardKey.arrowLeft): () => jump(-1),
      const SingleActivator(LogicalKeyboardKey.arrowRight): () => jump(1),
      const SingleActivator(LogicalKeyboardKey.arrowLeft, shift: true): () => jump(-10),
      const SingleActivator(LogicalKeyboardKey.arrowRight, shift: true): () => jump(10),
      if (s.managerOpen) ...{
        const SingleActivator(LogicalKeyboardKey.arrowUp): () => jump(0, -1),
        const SingleActivator(LogicalKeyboardKey.arrowDown): () => jump(0, 1),
      },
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
    final i = s.managerPick ?? s.status.value.photo.round();
    s.decide(i, !s.used(i));
  }

  /// These act once, however long they are held.
  static final _once = {
    LogicalKeyboardKey.space, LogicalKeyboardKey.escape, LogicalKeyboardKey.keyM, LogicalKeyboardKey.keyR, //
    LogicalKeyboardKey.keyK, LogicalKeyboardKey.keyX, LogicalKeyboardKey.keyE,
  };

  bool _typing(BuildContext? at) => at?.findAncestorWidgetOfExactType<EditableText>() != null;

  /// A press with the mouse takes the keyboard away from the button it was on, so Space plays again.
  void _pressed(PointerDownEvent _) {
    final at = FocusManager.instance.primaryFocus;
    if (at != _keyboard && _keyboard.hasFocus && !_typing(at?.context)) at?.unfocus();
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    final at = FocusManager.instance.primaryFocus?.context;
    if (_typing(at) || e is KeyUpEvent) return KeyEventResult.ignored;
    // A button or a switch that has the keyboard is pressed with Space.
    if (e.logicalKey == LogicalKeyboardKey.space && at != null && Actions.maybeFind<ActivateIntent>(at) != null) return KeyEventResult.ignored;
    for (final k in _keys.entries) {
      if (k.key.accepts(e, HardwareKeyboard.instance)) {
        if (e is! KeyRepeatEvent || !_once.contains(e.logicalKey)) k.value();
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) => Listener(onPointerDown: _pressed, child: _screen());

  Widget _screen() {
    return FocusScope(
      node: _keyboard,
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
              _both = !onPhone && c.maxWidth >= 1250;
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
              if (onPhone) return _phone(m, c.biggest, panel);
              return Column(
                children: [
                  _TopBar(s, _export, narrow: narrow),
                  if (s.cardGone) _cardGone,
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
                              if (panel != null && !_hidden)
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

  Widget get _cardGone => _Band(
    Icons.sd_card_alert_outlined,
    'The card is gone. Copying goes on when it is back.',
    action: TextButton(onPressed: () => s.run('without_card'), child: const Text('Go on without it')),
  );

  /// A phone shows one lane, the one that belongs to the open panel.
  Widget _strip() => ColoredBox(
    color: Tone.slate,
    child: ValueListenableBuilder(
      valueListenable: s.nearSong,
      builder: (context, song, lanes) => song && _panel == PanelKind.speed && !s.managerOpen ? SongView(s, height: TimelineView.speedHeight) : lanes!,
      child: TimelineView(s, camera: _panel == PanelKind.move, speed: _panel == PanelKind.speed, light: _panel == PanelKind.light, steady: _panel == PanelKind.steady && s.model?.align['on'] == true),
    ),
  );

  Widget _picture(Model m) => m.problem == null || m.duration > 0
      ? Preview(s)
      : Center(
          child: Text(m.problem!, style: TextStyle(color: Tone.fog)),
        );

  /// Upright: the picture on top, then one panel at a time, with the tabs at the thumb.
  /// Sideways: the panel beside the picture.
  Widget _phone(Model m, Size size, Widget? panel) {
    final open = s.managerOpen ? PhotoManager(s) : panel;
    final top = [
      _TopBar(s, _export, narrow: true, shape: size.width > size.height),
      if (s.cardGone) _cardGone,
      const Divider(height: 1),
    ];
    if (size.width > size.height) {
      return Column(
        children: [
          ...top,
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Column(
                    children: [
                      Expanded(
                        child: Padding(padding: const EdgeInsets.all(6), child: _picture(m)),
                      ),
                      // One row, because height is short.
                      Row(
                        children: [
                          _PlayButton(s),
                          Expanded(child: _strip()),
                        ],
                      ),
                    ],
                  ),
                ),
                if (open != null)
                  SizedBox(
                    width: s.managerOpen ? 340 : 300,
                    child: ColoredBox(color: Tone.slate, child: open),
                  ),
                _rail(Axis.vertical),
              ],
            ),
          ),
        ],
      );
    }
    final typing = View.of(context).viewInsets.bottom > 0;
    final aspect = switch (m.view['projection']) {
      'full' => 2.0,
      'planet' => 1.0,
      _ => num_(m.view['aspect'], 9 / 16),
    };
    return Column(
      children: [
        ...top,
        if (open == null)
          Expanded(child: _picture(m))
        else
          // As tall as the picture needs, but never so tall that the panel has no room. The photo
          // manager needs the most.
          SizedBox(height: math.min(size.width / aspect, size.height * (s.managerOpen ? 0.24 : (size.height < 720 ? 0.32 : 0.42))), width: double.infinity, child: _picture(m)),
        // While something is typed, the keyboard leaves room for the picture and the field only.
        Visibility(visible: !typing, child: const SizedBox(height: 8)),
        Visibility(visible: !typing, maintainState: true, child: Transport(s, narrow: true, shape: true)),
        Visibility(visible: !typing, maintainState: true, child: _strip()),
        if (open != null)
          Expanded(
            child: ColoredBox(color: Tone.slate, child: open),
          ),
        const Divider(height: 1),
        Visibility(visible: !typing, maintainState: true, child: _rail(Axis.horizontal)),
      ],
    );
  }

  Widget _rail(Axis axis) {
    final comparing = s.compare['mode'] != 'off';
    final items = [
      for (final k in PanelKind.values)
        _RailItem(
          kind: k,
          open: k == _panel && !_hidden,
          axis: axis,
          lit: k == PanelKind.compare && comparing,
          badge: (k == PanelKind.photos && s.model!.review.isNotEmpty) || (k == PanelKind.compare && comparing),
          count: k == PanelKind.photos ? s.model!.review.length : null,
          onTap: () => k == _panel && !_hidden ? setState(() => _panel = null) : _show(k),
        ),
    ];
    return SingleChildScrollView(
      scrollDirection: axis,
      child: axis == Axis.vertical ? Column(children: items) : Row(children: items),
    );
  }
}

class _Band extends StatelessWidget {
  const _Band(this.icon, this.text, {this.action});
  final IconData icon;
  final String text;
  final Widget? action;
  @override
  Widget build(BuildContext context) => Container(
    color: Tone.ridge,
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
    child: Row(
      children: [
        Icon(icon, size: 16, color: Tone.lamp),
        const SizedBox(width: 10),
        Expanded(child: Text(text, style: const TextStyle(fontSize: 13))),
        ?action,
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

/// The shapes that suit these photos. Flat ones have no surroundings to bend.
Map<String, (String, double)> shapesFor(Model m) => m.is360
    ? shapes
    : {
        asShot: ('flat', m.photoAspect),
        ...{
          for (final e in shapes.entries)
            if (e.value.$1 == 'flat') e.key: e.value,
        },
      };

const asShot = 'As shot';

String shapeOf(Model m) {
  final view = m.view;
  final p = view['projection'] as String;
  if (!m.is360 && (num_(view['aspect']) - m.photoAspect).abs() < 0.01) return asShot;
  if (p != 'flat') return shapes.entries.firstWhere((e) => e.value.$1 == p).key;
  final a = num_(view['aspect']);
  return shapes.entries.where((e) => e.value.$1 == 'flat').reduce((x, y) => (x.value.$2 - a).abs() <= (y.value.$2 - a).abs() ? x : y).key;
}

/// Chooses the shape of the video.
class ShapeMenu extends StatelessWidget {
  const ShapeMenu(this.s, {super.key});
  final Session s;

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    final shape = shapeOf(m);
    return Combo<String>(
      tip: 'Shape of the video',
      plain: true,
      label: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(Icons.crop, size: 16, color: Tone.fog),
          const SizedBox(width: 6),
          Flexible(
            child: Text(shape, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
          ),
        ],
      ),
      lines: [for (final k in shapesFor(m).keys) (value: k, child: Text(k), on: k == shape)],
      onPicked: (k) {
        final (p, a) = shapesFor(m)[k]!;
        s.edit({
          'view': {'projection': p, if (p == 'flat') 'aspect': a},
        });
      },
    );
  }
}

class _TopBar extends StatelessWidget {
  const _TopBar(this.s, this.onExport, {required this.narrow, this.shape = true});
  final Session s;
  final VoidCallback onExport;
  final bool narrow;

  /// Whether the video's shape is chosen up here. On an upright phone it is beside Play.
  final bool shape;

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

  /// Opens the export. While a video is made it says how far that is, and then that it is done,
  /// until somebody looked.
  Widget _export(ExportState x, bool busy) {
    final words = x.running
        ? 'Exporting${x.note == null ? ' ${(x.overall * 100).round()}%' : ''}'
        : x.failed.isNotEmpty
        ? 'Export failed'
        : switch (x.done.length) {
            0 => 'Export',
            1 => 'Video ready',
            final n => '$n videos ready',
          };
    final press = busy && x.idle ? null : onExport;
    if (!onPhone) return Tooltip(message: '$words${shortcut('E', ctrl: true)}', child: FilledButton(onPressed: press, child: Text(words, style: digits)));
    return IconButton.filled(
      tooltip: words,
      style: IconButton.styleFrom(backgroundColor: Tone.lamp, foregroundColor: Tone.dusk),
      onPressed: press,
      icon: x.running
          ? SizedBox.square(dimension: 20, child: CircularProgressIndicator(value: x.note == null ? x.overall : null, strokeWidth: 2.5, color: Tone.dusk))
          : Icon(x.idle ? Icons.file_upload_outlined : (x.failed.isEmpty ? Icons.check : Icons.error_outline), size: 20),
    );
  }

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    return SizedBox(
      height: 48,
      child: Row(
        children: [
          const SizedBox(width: 6),
          IconButton(tooltip: 'All projects', onPressed: s.leave, icon: const Icon(Icons.arrow_back, size: 20)),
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
                // A phone says it over the picture, where there is room.
                if (s.working != null && !onPhone) ...[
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
          IconButton(
            visualDensity: onPhone ? VisualDensity.compact : null,
            tooltip: 'Undo${shortcut('Z', ctrl: true)}',
            onPressed: m.raw['undo'] == true ? () => s.run('undo') : null,
            icon: const Icon(Icons.undo, size: 19),
          ),
          IconButton(
            visualDensity: onPhone ? VisualDensity.compact : null,
            tooltip: 'Redo${shortcut('Y', ctrl: true, mac: '⇧⌘Z')}',
            onPressed: m.raw['redo'] == true ? () => s.run('redo') : null,
            icon: const Icon(Icons.redo, size: 19),
          ),
          if (!onPhone) const SizedBox(width: 8),
          // Linking lives in the Camera panel; up here it only says a phone is connected.
          ValueListenableBuilder(
            valueListenable: s.phone,
            builder: (context, linked, _) => !linked
                ? const SizedBox()
                : IconButton(
                    tooltip: 'Phone connected',
                    onPressed: () => showDialog<void>(context: context, builder: (_) => PhoneSheet(s)),
                    icon: Icon(Icons.phone_android, size: 19, color: Tone.lamp),
                  ),
          ),
          if (shape) ShapeMenu(s),
          const SizedBox(width: 6),
          ValueListenableBuilder(valueListenable: s.export, builder: (context, x, _) => _export(x, m.busy)),
          const SizedBox(width: 12),
        ],
      ),
    );
  }
}

/// Play on its own, where there is no room for the rest. Stops a recording too.
class _PlayButton extends StatelessWidget {
  const _PlayButton(this.s);
  final Session s;
  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: s.status,
    builder: (context, st, _) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: IconButton.filledTonal(
        tooltip: '${st.playing ? 'Pause' : 'Play'}${shortcut('Space')}',
        style: IconButton.styleFrom(backgroundColor: st.recording ? Tone.brake : Tone.ridge, foregroundColor: Tone.snow),
        onPressed: st.recording ? s.toggleRecord : s.togglePlay,
        icon: Icon(st.recording ? Icons.stop : (st.playing ? Icons.pause : Icons.play_arrow)),
      ),
    ),
  );
}

/// Play, the time, and the live speed: a button that opens its slider.
class Transport extends StatefulWidget {
  const Transport(this.s, {super.key, this.narrow = false, this.shape = false});
  final Session s;
  final bool narrow;

  /// Whether the video's shape is chosen here too.
  final bool shape;
  @override
  State<Transport> createState() => _TransportState();
}

class _TransportState extends State<Transport> {
  bool _open = false;
  Session get s => widget.s;

  @override
  Widget build(BuildContext context) {
    final narrow = widget.narrow;
    return ValueListenableBuilder(
      valueListenable: s.status,
      builder: (context, st, _) {
        final slider = RateSlider(st.rate, s.setRate);
        return Padding(
          padding: EdgeInsets.fromLTRB(onPhone ? 4 : 12, 0, onPhone ? 6 : 12, 8),
          child: Row(
            children: [
              if (!narrow || onPhone) ...[
                IconButton(
                  tooltip: 'Back to the beginning${shortcut('Home')}',
                  constraints: const BoxConstraints.tightFor(width: 34, height: 40),
                  padding: EdgeInsets.zero,
                  onPressed: () => s.seekPhoto(s.model!.from.toDouble()),
                  icon: Icon(Icons.skip_previous, color: Tone.fog, size: 19),
                ),
                const SizedBox(width: 4),
              ],
              IconButton.filledTonal(
                tooltip: '${st.playing ? 'Pause' : 'Play'}${shortcut('Space')}',
                style: IconButton.styleFrom(backgroundColor: Tone.ridge, foregroundColor: Tone.snow),
                onPressed: s.togglePlay,
                icon: Icon(st.playing ? Icons.pause : Icons.play_arrow),
              ),
              const SizedBox(width: 10),
              // Where there is little room, the open slider takes the place of the rest.
              if (narrow && _open)
                Expanded(child: slider)
              else ...[
                // Long times get smaller rather than push the rest out.
                Expanded(
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    alignment: Alignment.centerLeft,
                    child: Row(
                      children: [
                        Text('${clock(st.t)} / ${clock(st.duration)}', style: digits.copyWith(fontSize: 13)),
                        if (!narrow) ...[
                          const SizedBox(width: 12),
                          Tooltip(
                            message: 'The arrow keys go to the next photo, with Shift ten further',
                            child: Text('photo ${st.photo.round() + 1}', style: quiet.merge(digits)),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
                if (_open) SizedBox(width: 190, child: slider),
              ],
              Tooltip(
                message: 'Playback speed',
                child: TextButton.icon(
                  style: TextButton.styleFrom(
                    foregroundColor: _open || st.rate != 1 ? Tone.lamp : Tone.snow,
                    backgroundColor: _open ? Tone.ridge : null,
                    padding: const EdgeInsets.symmetric(horizontal: 8),
                    minimumSize: const Size(0, 40),
                  ),
                  onPressed: () => setState(() => _open = !_open),
                  icon: const Icon(Icons.speed, size: 16),
                  label: Text(times(st.rate), style: digits.copyWith(fontSize: 13)),
                ),
              ),
              // While recording, stopping is always at hand.
              if (st.recording) ...[
                const SizedBox(width: 8),
                FilledButton.icon(
                  style: FilledButton.styleFrom(backgroundColor: Tone.snow, foregroundColor: Tone.dusk),
                  onPressed: s.toggleRecord,
                  icon: const Icon(Icons.stop, size: 18),
                  label: const Text('Stop'),
                ),
              ] else if (widget.shape && !_open)
                Flexible(flex: 0, child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 124), child: ShapeMenu(s))),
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
  const Notices(this.notice, {super.key, this.detail, this.action, required this.child});
  final ValueNotifier<String?> notice;

  /// Takes what more there is to say about the notice being shown, if anything.
  final String? Function()? detail;

  /// Takes the button that goes with it, if any.
  final (String, VoidCallback)? Function()? action;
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
    final more = widget.detail?.call();
    final button = more == null ? widget.action?.call() : ('Details', () => _details(more));
    scheduleMicrotask(() {
      if (!mounted) return;
      widget.notice.value = null;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(
            content: Text(text),
            width: 460,
            duration: Duration(seconds: button == null ? 6 : 10),
            // One with a button stays until it is closed, but on a phone it would cover the tabs.
            persist: button != null && !onPhone,
            showCloseIcon: button != null,
            action: button == null ? null : SnackBarAction(label: button.$1, onPressed: button.$2),
          ),
        );
    });
    if (kDebugMode) debugPrint(text);
  }

  void _details(String text) => showDialog<void>(
    context: context,
    builder: (c) => AlertDialog(
      title: const Text('Details'),
      content: SelectableText(text),
      actions: [TextButton(onPressed: () => Navigator.of(c).pop(), child: const Text('Close'))],
    ),
  );

  @override
  Widget build(BuildContext context) => widget.child;
}

/// One panel button. Calm on purpose: no ripple, the same icon open or closed,
/// and a thin amber bar on the side that faces the panel.
class _RailItem extends StatefulWidget {
  const _RailItem({required this.kind, required this.open, required this.axis, required this.lit, required this.badge, required this.count, required this.onTap});
  final PanelKind kind;
  final bool open, lit, badge;
  final Axis axis;
  final int? count;
  final VoidCallback onTap;

  @override
  State<_RailItem> createState() => _RailItemState();
}

class _RailItemState extends State<_RailItem> {
  bool _hover = false, _focus = false;

  @override
  Widget build(BuildContext context) {
    final w = widget;
    final edge = BorderSide(color: w.open ? Tone.lamp : Colors.transparent, width: 2);
    return MergeSemantics(
      child: FocusableActionDetector(
        mouseCursor: SystemMouseCursors.click,
        onShowHoverHighlight: (on) => setState(() => _hover = on),
        onShowFocusHighlight: (on) => setState(() => _focus = on),
        actions: {
          ActivateIntent: CallbackAction<ActivateIntent>(
            onInvoke: (_) {
              w.onTap();
              return null;
            },
          ),
        },
        child: Semantics(
          button: true,
          selected: w.open,
          label: w.kind.label,
          onTap: w.onTap,
          excludeSemantics: true,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: w.onTap,
            child: AnimatedContainer(
              duration: const Duration(milliseconds: 120),
              width: 68,
              height: 52,
              // Round the one that has the keyboard.
              foregroundDecoration: _focus ? BoxDecoration(border: Border.all(color: Tone.snow, width: 1.5)) : null,
              decoration: BoxDecoration(
                color: w.open ? Tone.slate : (_hover ? Tone.slate.withValues(alpha: 0.5) : null),
                border: w.axis == Axis.vertical ? Border(left: edge) : Border(top: edge),
              ),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Badge(
                    isLabelVisible: w.badge,
                    smallSize: 7,
                    backgroundColor: Tone.lamp,
                    textColor: onLamp,
                    label: w.count != null ? Text('${w.count}') : null,
                    child: Icon(w.kind.icon, size: 20, color: w.open || w.lit ? Tone.lamp : (_hover ? Tone.snow : Tone.fog)),
                  ),
                  const SizedBox(height: 4),
                  Text(w.kind.label, style: TextStyle(fontSize: 11, color: w.open || _hover ? Tone.snow : Tone.fog)),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
