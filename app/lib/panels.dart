/// The side panels. Each one edits a part of the project.
library;

import 'dart:io';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'app_icon.dart' show writeLogo;
import 'device.dart';
import 'ease.dart';
import 'engine.dart';
import 'export_sheet.dart' show exportFps;
import 'histogram.dart';
import 'phone_sheet.dart';
import 'point_card.dart';
import 'session.dart';
import 'song_view.dart';
import 'style.dart';
import 'timing_editor.dart' show KeysEditor, NumberField, TimingEditor;

enum PanelKind {
  photos('Photos', Icons.photo_library_outlined),
  steady('Steady', Icons.video_stable_outlined),
  light('Light', Icons.exposure_outlined),
  move('Framing', Icons.videocam_outlined),
  speed('Timing', Icons.timer_outlined),
  look('Colour', Icons.tune),
  effects('Effects', Icons.auto_awesome_outlined),
  overlay('Overlay', Icons.layers_outlined),
  compare('Compare', Icons.compare_outlined);

  const PanelKind(this.label, this.icon);
  final String label;
  final IconData icon;
}

class SidePanel extends StatelessWidget {
  const SidePanel(this.s, this.kind, {super.key});
  final Session s;
  final PanelKind kind;

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    return Material(
      color: Tone.slate,
      child: ListView(
        padding: const EdgeInsets.only(bottom: 20),
        children: [
          if (m.view['projection'] == 'full' && (kind == PanelKind.move || kind == PanelKind.overlay))
            const Padding(padding: EdgeInsets.fromLTRB(16, 12, 16, 0), child: Quiet('The full 360 video is saved without this.')),
          ...switch (kind) {
            PanelKind.photos => [_Review(s, m), _Section(s, m), _Gaps(s, m)],
            PanelKind.steady => [_Steady(s, m)],
            PanelKind.light => [_Light(s, m)],
            PanelKind.move => [_Takes(s, m), _Keys(s, m), _View(s, m)],
            PanelKind.speed => [_Pace(s, m), _Speed(s, m), _Music(s, m)],
            PanelKind.look => [_Look(s, m)],
            PanelKind.effects => [_Effects(s, m)],
            PanelKind.overlay => [_Overlay(s, m)],
            PanelKind.compare => [_Compare(s, m)],
          },
        ],
      ),
    );
  }
}

/// The ways a gap can be filled, called the same everywhere.
const gapNames = {'blend': 'Blend', 'motion': 'Motion', 'ai': 'AI'};

const _reasons = {
  'black': 'Black photo',
  'unreadable': 'Damaged file',
  'brighter': 'Brighter than its neighbours',
  'darker': 'Darker than its neighbours',
  'weak_match': 'Hard to line up',
};

String reasonOf(Json v) {
  final r = _reasons[v['reason']] ?? 'Left out by you';
  final a = num_(v['amount']);
  return a > 0.01 && (v['reason'] == 'brighter' || v['reason'] == 'darker') ? '$r by ${(a * 100).round()}%' : r;
}

class _Review extends StatelessWidget {
  const _Review(this.s, this.m);
  final Session s;
  final Model m;

  @override
  Widget build(BuildContext context) {
    final f = s.frames;
    final out = [
      if (f != null)
        for (var i = m.from; i < math.min(m.to, f.used.length); i++)
          if (!f.used[i]) i,
    ];
    // A count is no button while the manager already shows those photos.
    bool showing(String what) => s.managerOpen && s.managerShow == what;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _ManagerTile(s),
        // The photos themselves are in the manager; here only how many, and what counts as odd.
        Part('Photos', [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              _Count(
                m.review.isEmpty ? 'All good' : '${m.review.length} to review',
                m.review.isEmpty ? 'Nothing odd found' : 'Brightness jumps, or hard to line up',
                m.review.isEmpty ? Icons.check_circle_outline : Icons.help_outline,
                m.review.isEmpty || showing('review') ? null : () => s.showManager(true, show: 'review'),
              ),
              _Count(
                out.isEmpty ? 'None left out' : '${out.length} left out',
                'Black or damaged, or left out by you${shortcut('X')}',
                Icons.block,
                out.isEmpty || showing('out') ? null : () => s.showManager(true, show: 'out'),
              ),
            ],
          ),
          const SizedBox(height: 4),
          if (m.review.length > 1)
            Padding(
              padding: const EdgeInsets.only(top: 4, bottom: 6),
              child: Wrap(
                spacing: 8,
                children: [
                  SmallButton('Leave all out', () => s.run('exclude_review')),
                  SmallButton(
                    'Keep all',
                    () => s.edit({
                      'decisions': {for (final i in m.review) '$i': true},
                    }),
                  ),
                ],
              ),
            ),
          Dial(
            label: 'Brightness jump to review',
            value: num_(m.edit['threshold']),
            min: 0.02,
            max: 0.6,
            reset: 0.15,
            onChanged: (v) => s.edit({'threshold': v}, label: 'threshold'),
            onEnd: s.settle,
          ),
        ]),
        const Divider(),
      ],
    );
  }
}

/// A count that opens the photo manager on those photos, as wide as its words.
class _Count extends StatelessWidget {
  const _Count(this.title, this.note, this.icon, this.onTap);
  final String title, note;
  final IconData icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: note,
    child: Material(
      color: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(6),
        side: BorderSide(color: Tone.ridge),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: EdgeInsets.fromLTRB(10, 7, onTap == null ? 12 : 6, 7),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 16, color: onTap == null ? Tone.fog : Tone.lamp),
              const SizedBox(width: 7),
              Text(title, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
              if (onTap != null) Icon(Icons.chevron_right, size: 16, color: Tone.fog),
            ],
          ),
        ),
      ),
    ),
  );
}

class _Section extends StatelessWidget {
  const _Section(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) => Part('Trim timelapse', [
    Text('Photos ${m.from + 1} to ${m.to}, ${m.to - m.from} in total.', style: const TextStyle(fontSize: 13)),
    const Quiet('Or drag the ends in the Photos lane.'),
    ValueListenableBuilder(
      valueListenable: s.status,
      builder: (context, st, _) {
        final p = st.photo.round();
        return Wrap(
          spacing: 8,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            SmallButton(
              'Start here',
              p > m.from && p < m.to - 1
                  ? () => s.edit({
                      'section': [p, m.to],
                    })
                  : null,
              icon: Icons.first_page,
            ),
            SmallButton(
              'End here',
              p > m.from && p < m.to - 1
                  ? () => s.edit({
                      'section': [m.from, p + 1],
                    })
                  : null,
              icon: Icons.last_page,
            ),
            // Rarely needed, so only an icon, on the same line.
            IconButton(
              tooltip: 'Reset to every photo',
              visualDensity: VisualDensity.compact,
              iconSize: 18,
              onPressed: m.from > 0 || m.to < m.count
                  ? () => s.edit({
                      'section': [0, m.count],
                    })
                  : null,
              icon: const Icon(Icons.restart_alt),
            ),
          ],
        );
      },
    ),
  ]);
}

/// AI pictures being made, with a way to stop. Nothing when idle.
class AiProgress extends StatelessWidget {
  const AiProgress(this.s, {super.key});
  final Session s;
  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([s, s.ai]),
    builder: (context, _) {
      final a = s.ai.value;
      final raw = s.model?.raw ?? const {};
      final (text, button, op) = a.running
          ? ('Making AI in-betweens, ${a.done} of ${a.total}', 'Stop', 'ai_stop')
          : raw['ai_stopped'] == true
          ? ('AI in-betweens stopped, ${raw['ai_wanted']} left', 'Resume', 'ai_resume')
          : (null, '', '');
      if (text == null) return const SizedBox.shrink();
      return Row(
        children: [
          Flexible(child: Quiet(text)),
          const SizedBox(width: 8),
          TextButton(onPressed: () => s.run(op), child: Text(button)),
        ],
      );
    },
  );
}

class _Gaps extends StatelessWidget {
  const _Gaps(this.s, this.m);
  final Session s;
  final Model m;

  /// The middle of the next filled gap after the playhead, or of the first one.
  double? _nextGap() {
    final all = [
      for (final g in m.raw['gaps'] as List? ?? const [])
        if (g['filled'] == true) num_(g['at']) + (num_(g['len']) + 1) / 2,
    ];
    return all.where((f) => f > s.status.value.photo + 0.01).firstOrNull ?? all.firstOrNull;
  }

  @override
  Widget build(BuildContext context) {
    final auto = gapNames[m.ai ? 'ai' : m.raw['gap_auto']] ?? 'Blend';
    final closed = m.raw['closed_gaps'] as int? ?? 0;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Divider(),
        Part('Missing photos', [
          Choice<String?>({
            null: 'Auto ($auto)',
            for (final e in gapNames.entries)
              if (e.key != 'ai' || m.ai) e.key: e.value,
          }, m.edit['gap'] as String?, (v) => s.edit({'gap': v})),
          Quiet('For every gap not set on its own.${m.ai ? ' Motion shows until the AI pictures are ready.' : ''}'),
          AiProgress(s),
          if (closed > 0) Quiet('$closed ${closed == 1 ? 'gap is' : 'gaps are'} skipped, so time jumps there.'),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (_nextGap() case final at?) SmallButton('Show a gap', () => s.seekPhoto(at), icon: Icons.visibility_outlined),
              SmallButton('Choose per gap', () => s.showManager(true, show: 'gaps'), icon: Icons.checklist),
            ],
          ),
        ]),
        const Divider(),
        Part('From photo to photo', [
          Choice<String>(const {'crossfade': 'Crossfade', 'hold': 'Hold', 'trail': 'Motion trail', 'flow': 'Flow', 'all': 'Mix all'}, m.edit['blend'] as String, (v) {
            s.edit({'blend': v});
            // On a photo itself all of these look the same. Halfway to the next one they do not.
            final st = s.status.value;
            if (!st.playing && (st.photo - st.photo.round()).abs() < 0.2) s.seekPhoto(math.min(st.photo.round() + 0.5, m.to - 1));
          }),
          Quiet(switch (m.edit['blend']) {
            'hold' => 'Every photo stays until the next one.',
            'trail' => 'Moving lights leave a short trail.',
            'flow' => 'Moves things between photos. Best at slow speed.',
            'all' => 'In fast parts, every photo that passes is mixed in, like motion blur. Slower to export.',
            _ => 'Each photo melts into the next.',
          }),
        ]),
      ],
    );
  }
}

class _Steady extends StatelessWidget {
  const _Steady(this.s, this.m);
  final Session s;
  final Model m;

  @override
  Widget build(BuildContext context) {
    final a = m.align;
    final anchor = a['anchor'] as Json;
    final kind = anchor['kind'] as String;
    // Off, nothing below is used, and nothing is worked out.
    final on = a['on'] as bool;
    final axes = [for (final v in a['axes'] as List) num_(v, 1)];
    void set(Json v, [String? label]) => s.edit({'align': v}, label: label);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Steady picture', [
          Toggle('Line up the photos', on, (v) => set({'on': v})),
          if (!on) const Quiet('The photos stay exactly as they were taken.'),
          if (on) ...[
          const SizedBox(height: 6),
          const Text('Lock to', style: TextStyle(fontSize: 13)),
          const SizedBox(height: 6),
          Choice<String>(
            m.is360
                ? const {'ground': 'Ground', 'mount': 'Car or tripod', 'outside': 'Outside', 'area': 'Area I draw'}
                : const {'ground': 'All but the top', 'area': 'Area I draw'},
            kind,
            (k) {
              set({
                'anchor': k == 'area' ? {'kind': 'area', 'x0': 0.4, 'y0': 0.5, 'x1': 0.6, 'y1': 0.65, 'photo': s.status.value.photo.round()} : {'kind': k},
              });
            },
          ),
          Quiet(switch (kind) {
            'mount' => 'Keeps the car or tripod still while the world moves past.',
            'outside' => 'Keeps the scenery at the horizon still and ignores the car.',
            'area' => 'Draw a box around something that should stay still.',
            _ => m.is360 ? 'Keeps everything below the sky still.' : 'Leaves out the top third, where the sky moves.',
          }),
          if (kind == 'area') AreaPicker(s, anchor),
          ValueListenableBuilder(
            valueListenable: s.showSteady,
            builder: (context, on, _) => Found(
              s,
              'correction',
              child: Toggle('Show the correction on the picture', on, (v) => s.showSteady.value = v, note: on ? 'The trail shows the last turns, ten times larger.' : null),
            ),
          ),
          if (!m.is360) const Quiet('The picture is zoomed in just enough to hide the moving edges.'),
          ],
        ]),
        if (on) const Divider(),
        if (on) Part('How much', [
          Choice<String>(const {'lock': 'Lock completely', 'jumps': 'Only remove jumps'}, a['mode'] as String, (v) => set({'mode': v})),
          Dial(label: 'Strength', value: num_(a['strength']), reset: 1, onChanged: (v) => set({'strength': v}, 'align'), onEnd: s.settle),
          for (final (i, name) in const [(1, 'Sideways'), (0, 'Up and down'), (2, 'Rotation')])
            Dial(
              label: name,
              value: axes[i],
              reset: 1,
              onChanged: (v) => set({
                'axes': [...axes]..[i] = v,
              }, 'axis $i'),
              onEnd: s.settle,
            ),
        ]),
        const Divider(),
        Part('Horizon', [
          if (m.is360) ...[
            SmallButton('Level the horizon', s.helping.contains('level') ? null : () => s.tool('level', 'Looking for the horizon'), icon: Icons.straighten),
            Dial(
              label: 'Lean forward or back',
              value: num_(m.view['level_pitch']),
              min: -20,
              max: 20,
              reset: 0,
              unit: const Unit('°', digits: 1),
              onChanged: (v) => s.edit({
                'view': {'level_pitch': v},
              }, label: 'lp'),
              onEnd: s.settle,
            ),
          ],
          Dial(
            label: 'Lean left or right',
            value: num_(m.view['level_roll']),
            min: -20,
            max: 20,
            reset: 0,
            unit: const Unit('°', digits: 1),
            onChanged: (v) => s.edit({
              'view': {'level_roll': v},
            }, label: 'lr'),
            onEnd: s.settle,
          ),
          if (!m.is360) const Quiet('For a crooked tripod. Zooms in just enough to hide the corners.'),
        ]),
        if (s.frames case final f?) ...[
          const Divider(),
          Part('Measured movement', [
            Graph([(f.yaw, Tone.twilight, 'Sideways'), (f.pitch, Tone.aurora, 'Up and down'), (f.roll, Tone.lamp, 'Rotation')], s: s),
          ]),
        ],
      ],
    );
  }
}

/// A setting that scrolls into view and lights up for a moment when asked for by [name].
class Found extends StatefulWidget {
  const Found(this.s, this.name, {super.key, required this.child, this.align = 0.3});
  final Session s;

  /// How far down it ends up.
  final double align;
  final String name;
  final Widget child;
  @override
  State<Found> createState() => _FoundState();
}

class _FoundState extends State<Found> with SingleTickerProviderStateMixin {
  late final _light = AnimationController(vsync: this, duration: const Duration(milliseconds: 1800), value: 1);

  @override
  void initState() {
    super.initState();
    widget.s.found.addListener(_look);
    _look();
  }

  @override
  void dispose() {
    widget.s.found.removeListener(_look);
    _light.dispose();
    super.dispose();
  }

  void _look() {
    if (widget.s.found.value != widget.name) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      widget.s.found.value = null;
      Scrollable.ensureVisible(context, alignment: widget.align, duration: const Duration(milliseconds: 200));
      _light.forward(from: 0);
    });
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _light,
    builder: (context, child) => DecoratedBox(
      decoration: BoxDecoration(
        color: Tone.lamp.withValues(alpha: 0.35 * (1 - _light.value)),
        borderRadius: BorderRadius.circular(6),
      ),
      child: child,
    ),
    child: widget.child,
  );
}

/// Draws the anchor area on a photo of the whole surroundings.
class AreaPicker extends StatefulWidget {
  const AreaPicker(this.s, this.anchor, {super.key});
  final Session s;
  final Json anchor;
  @override
  State<AreaPicker> createState() => _AreaPickerState();
}

class _AreaPickerState extends State<AreaPicker> {
  Offset? _from, _to;
  int _photo = 0;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: widget.s.status,
    builder: (context, st, _) {
      final n = widget.s.model?.count ?? 0;
      if (n == 0) return const SizedBox();
      // While playing it stays on one photo, to be drawn on in peace.
      if (!st.playing) _photo = st.photo.round().clamp(0, n - 1);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _picker(_photo.clamp(0, n - 1)),
          Quiet('Photo ${_photo + 1}, at the playhead, as the camera took it. The box counts for every photo.'),
        ],
      );
    },
  );

  Widget _picker(int i) {
    return AspectRatio(
      aspectRatio: widget.s.model!.photoAspect,
      child: LayoutBuilder(
        builder: (context, c) {
          final size = c.biggest;
          Offset part(Offset p) => Offset((p.dx / size.width).clamp(0, 1), (p.dy / size.height).clamp(0, 1));
          final (a, b) = _from != null
              ? (_from!, _to!)
              : (Offset(num_(widget.anchor['x0']), num_(widget.anchor['y0'])), Offset(num_(widget.anchor['x1']), num_(widget.anchor['y1'])));
          final r = Rect.fromPoints(a, b);
          return GestureDetector(
            onPanStart: (d) => setState(() => _from = _to = part(d.localPosition)),
            onPanUpdate: (d) => setState(() => _to = part(d.localPosition)),
            onPanEnd: (_) {
              final r = Rect.fromPoints(_from!, _to!);
              setState(() => _from = _to = null);
              if (r.width > 0.02 && r.height > 0.02) {
                widget.s.edit({
                  'align': {
                    'anchor': {'kind': 'area', 'x0': r.left, 'y0': r.top, 'x1': r.right, 'y1': r.bottom, 'photo': i},
                  },
                });
              }
            },
            child: Stack(
              fit: StackFit.expand,
              children: [
                Image.file(
                  File(widget.s.model!.preview(i)),
                  fit: BoxFit.fill,
                  gaplessPlayback: true,
                  cacheWidth: 640,
                  errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                ),
                Positioned(
                  left: r.left * size.width,
                  top: r.top * size.height,
                  width: r.width * size.width,
                  height: r.height * size.height,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      border: Border.all(color: Tone.lamp, width: 2),
                      color: Tone.lamp.withValues(alpha: 0.15),
                    ),
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}

/// How far down a flat photo its sky ends.
Widget _skyEnds(Session s, Model m) => Dial(
  label: 'The sky ends',
  value: num_(m.view['horizon'], 0.5),
  reset: 0.5,
  unit: const Unit('% down', of: 100),
  onChanged: (v) => s.edit({
    'view': {'horizon': v},
  }, label: 'horizon'),
  onEnd: s.settle,
);

class _Light extends StatelessWidget {
  const _Light(this.s, this.m);
  final Session s;
  final Model m;
  static const presets = {
    'starlight': ('Stars and aurora', 'Measures only the ground, so the sky keeps its real changes.'),
    'sunset': ('Sunset or sunrise', 'Follows the light as it goes and hides the steps of the camera.'),
    'afternoon': ('Afternoon', 'Evens out passing clouds, slowly.'),
    'site': ('Building site by day', 'One steady level over days of changing weather.'),
    'road_trip': ('Road trip', 'Measures the car around the camera.'),
    'custom': ('Custom', 'Your own recipe. It starts from the mode you had.'),
    'off': ('Off', 'Photos stay as they are.'),
  };

  @override
  Widget build(BuildContext context) {
    final p = m.light['preset'] as String;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Even out the light', [
          Choice<String>(
            {
              for (final e in presets.entries)
                // A flat photo shows no car around the camera.
                if (m.is360 || e.key != 'road_trip' || p == e.key) e.key: e.value.$1,
            },
            p,
            (v) => s.edit({
              'light': {
                'preset': v,
                // A first recipe starts from the mode it replaces. One already made stays.
                if (v == 'custom' && p != 'off' && !_LightInside.made(m.light['custom'])) 'custom': ?s.frames?.lightRecipe,
              },
            }),
          ),
          Quiet(presets[p]!.$2),
          if (s.frames case final f? when p == 'custom') ...[const SizedBox(height: 6), _LightInside(s, f, m.is360), const SizedBox(height: 10)],
          if (p != 'off')
            Dial(
              label: 'Strength',
              value: num_(m.light['strength']),
              reset: 1,
              onChanged: (v) => s.edit({
                'light': {'strength': v},
              }, label: 'light'),
              onEnd: s.settle,
            ),
          // Where the ground of a flat photo begins can't be known.
          if (!m.is360 && p == 'starlight') _skyEnds(s, m),
        ]),
        const Divider(),
        if (s.frames case final f?) ...[
          Part('Brightness', [
            Graph([(f.sky, Tone.aurora, 'Sky'), (f.ground, Tone.fog, 'Ground')], s: s),
          ]),
          Part('Correction', [
            Graph([(f.gain, Tone.lamp, 'Factor')], s: s),
          ]),
        ],
      ],
    );
  }
}

class _Takes extends StatelessWidget {
  const _Takes(this.s, this.m);
  final Session s;
  final Model m;

  @override
  Widget build(BuildContext context) {
    final takes = m.takes.reversed.toList();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Recorded moves', [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              ValueListenableBuilder(
                valueListenable: s.status,
                builder: (context, st, _) => Tooltip(
                  message: '${st.recording ? 'Stop recording' : 'Record how you move the view'}${shortcut('R')}',
                  child: FilledButton.icon(
                    style: FilledButton.styleFrom(backgroundColor: st.recording ? Tone.snow : Tone.brake, foregroundColor: Tone.dusk),
                    onPressed: s.toggleRecord,
                    icon: Icon(st.recording ? Icons.stop : Icons.fiber_manual_record, size: 18),
                    label: Text(st.recording ? 'Stop' : 'Record'),
                  ),
                ),
              ),
              if (onPhone)
                ValueListenableBuilder(
                  valueListenable: s.following,
                  builder: (context, on, _) => Tooltip(
                    message: on ? 'Stop aiming with the phone' : 'Turn the phone to look around',
                    child: FilledButton.icon(
                      style: FilledButton.styleFrom(backgroundColor: on ? Tone.lamp : Tone.ridge, foregroundColor: on ? Tone.dusk : Tone.snow),
                      onPressed: () => s.follow(!on),
                      icon: const Icon(Icons.explore_outlined, size: 18),
                      label: const Text('Gyro aim'),
                    ),
                  ),
                )
              else
                ValueListenableBuilder(
                  valueListenable: s.phone,
                  builder: (context, linked, _) => OutlinedButton.icon(
                    onPressed: () => showDialog<void>(context: context, builder: (_) => PhoneSheet(s)),
                    icon: Icon(Icons.phone_android, size: 18, color: linked ? Tone.lamp : null),
                    label: Text(linked ? 'Phone connected' : 'Steer with your phone'),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 8),
          // One line of help. A connected controller's buttons are in its tooltip.
          ValueListenableBuilder(
            valueListenable: s.pad,
            builder: (context, pad, _) {
              final line = takes.isEmpty
                  ? 'Press Record and drag the picture while it plays${pad == null ? ', or use a game controller' : ', or use the $pad'}.'
                  : 'Drag the ends of a move in its lane to trim it.${takes.length > 1 ? ' Where moves overlap, each says how it joins the ones below.' : ''}';
              return pad == null ? Quiet(line) : Tooltip(message: padGuide.map((g) => '${g.$1}: ${g.$2}').join('\n'), child: Quiet(line));
            },
          ),
          for (final t in takes) _TakeCard(s, t, front: t == takes.first, open: t.id == s.selectedTake, stacked: takes.length > 1),
          if (takes.where((t) => t.enabled).length > 1)
            Dial(
              label: 'Ease from one move to the next',
              value: num_(m.edit['ease']),
              max: 120,
              reset: 12,
              unit: Unit.photos,
              onChanged: (v) => s.edit({'ease': v}, label: 'ease'),
              onEnd: s.settle,
            ),
          const SizedBox(height: 6),
          SmallButton('Follow the aurora', s.helping.contains('aurora') ? null : () => s.tool('aurora', 'Following the aurora'), icon: Icons.auto_awesome),
        ]),
        const Divider(),
      ],
    );
  }
}

class _TakeCard extends StatelessWidget {
  const _TakeCard(this.s, this.t, {required this.front, required this.open, required this.stacked});
  final Session s;
  final Take t;

  /// Whether there are other moves it could overlap.
  final bool front, open, stacked;

  static const _joins = {'replace': 'Replace', 'mix': 'Mix', 'add': 'Add on top'};
  static const _joinNotes = {
    'replace': 'Takes over where it overlaps, easing in and out at its ends.',
    'mix': 'Lands between itself and the moves below.',
    'add': 'Adds its turning to the moves below, from nothing at its start.',
  };

  void _set(Json v) => s.tune(t.id, v);

  static const _follows = {'all': 'All of it', 'bright': 'Brightest', 'large': 'Largest', 'lively': 'Liveliest'};
  static const _followNotes = {
    'all': 'Aims at the middle of all the aurora.',
    'bright': 'Aims at the brightest spot.',
    'large': 'Aims at the largest patch.',
    'lively': 'Aims at the patch that changes most.',
  };

  /// What of the aurora is followed, and how. The move is found again with each change.
  List<Widget> _aurora(Json a) {
    final follow = a['follow'] as String;
    void set(Json v) => _set({'aurora': v});
    Widget dial(String label, String key, double normal, {double min = 0, double max = 1, Unit unit = Unit.percent, String Function(double)? show}) =>
        Dial(label: label, value: num_(a[key], normal), min: min, max: max, reset: normal, unit: unit, show: show, onChanged: (v) => set({key: v}), onEnd: s.settle);
    String Function(double) side(String less, String more) =>
        (v) => v.abs() < 0.005 ? 'Middle' : '${v < 0 ? less : more} ${(v.abs() * 100).round()}%';
    return [
      const SizedBox(height: 4),
      Text('What it follows', style: quiet),
      const SizedBox(height: 4),
      Choice<String>(_follows, follow, (v) {
        set({'follow': v});
        s.settle();
      }),
      Quiet(_followNotes[follow] ?? ''),
      if (follow != 'all') dial('Goes over to another patch', 'change', 0.3, show: (v) => v < 0.005 ? 'Never' : (v > 0.995 ? 'At once' : '${(v * 100).round()}%')),
      dial('Left or right end', 'along', 0, min: -1, show: side('Left', 'Right')),
      dial('Lower edge or top', 'height', 0, min: -1, show: side('Lower', 'Top')),
      dial('Calm', 'calm', 0.5),
      dial('Ahead or behind', 'ahead', 0, min: -60, max: 60, show: (v) => v.abs() < 0.5 ? 'Along with it' : '${v.abs().round()} photos ${v > 0 ? 'ahead' : 'behind'}', unit: Unit.photos),
      dial('Faintest glow that counts', 'faint', 0.5, min: 0.05, max: 0.95),
      dial('Ground in the picture', 'ground', 0.15, max: 0.5, show: (v) => v < 0.005 ? 'As it comes' : 'At least ${(v * 100).round()}%'),
      dial('Zooms with its size', 'zoom', 0),
      const Divider(),
    ];
  }

  Future<void> _rename(BuildContext context) async {
    final name = await askText(context, 'Name of the move', t.name, button: 'Rename');
    if (name != null) _set({'name': name});
  }

  @override
  Widget build(BuildContext context) => Container(
    margin: const EdgeInsets.only(bottom: 6),
    padding: const EdgeInsets.fromLTRB(10, 2, 4, 4),
    decoration: BoxDecoration(
      color: open ? Tone.ridge.withValues(alpha: 0.6) : null,
      border: Border.all(color: Tone.ridge),
      borderRadius: BorderRadius.circular(5),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          onTap: () {
            s.selectedTake = open ? null : t.id;
            s.refreshScreens();
          },
          child: Row(
            children: [
              Icon(open ? Icons.expand_more : Icons.chevron_right, size: 18, color: Tone.fog),
              const SizedBox(width: 4),
              Expanded(
                child: Text(t.name, style: TextStyle(fontSize: 13, color: t.enabled ? Tone.snow : Tone.fog)),
              ),
              Text('photos ${t.from.round() + 1} to ${t.to.round() + 1}', style: quiet.copyWith(fontSize: 11)),
              GoButton('Go to where it begins', () => s.seekPhoto(t.from)),
              SizedBox(
                height: 30,
                child: FittedBox(
                  child: Switch(value: t.enabled, onChanged: (v) => _set({'enabled': v})),
                ),
              ),
            ],
          ),
        ),
        if (open)
          Padding(
            padding: const EdgeInsets.only(right: 8),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (t.aurora != null) ..._aurora(t.aurora!),
                // One that was mixed or added stays so when it is left alone.
                if (stacked || t.join != 'replace') ...[
                  const SizedBox(height: 4),
                  Text('Over the ${stacked ? 'moves' : 'view'} below', style: quiet),
                  const SizedBox(height: 4),
                  Choice<String>(_joins, t.join, (v) => _set({'join': v})),
                  Quiet((_joinNotes[t.join] ?? '').replaceAll('the moves below', stacked ? 'the moves below' : 'the view')),
                  if (t.join != 'replace')
                    Dial(
                      label: 'Strength',
                      value: t.strength,
                      max: 1,
                      reset: t.join == 'mix' ? 0.5 : 1,
                      onChanged: (v) => _set({'strength': v}),
                      onEnd: s.settle,
                    ),
                ],
                Dial(
                  label: 'Smoothing',
                  value: t.smoothing,
                  max: 120,
                  reset: 12,
                  unit: const Unit(' s', of: 1 / 60, digits: 2),
                  onChanged: (v) => _set({'smoothing': v}),
                  onEnd: s.settle,
                ),
                Dial(
                  label: 'Turn it sideways',
                  value: num_(t.adjust['yaw']),
                  min: -180,
                  max: 180,
                  reset: 0,
                  unit: Unit.degrees,
                  onChanged: (v) => _set({
                    'adjust': {'yaw': v},
                  }),
                  onEnd: s.settle,
                ),
                Dial(
                  label: 'Up and down',
                  value: num_(t.adjust['pitch']),
                  min: -60,
                  max: 60,
                  reset: 0,
                  unit: Unit.degrees,
                  onChanged: (v) => _set({
                    'adjust': {'pitch': v},
                  }),
                  onEnd: s.settle,
                ),
                Dial(
                  label: 'Zoom',
                  value: num_(t.adjust['zoom']),
                  min: -3,
                  max: 6,
                  reset: 0,
                  unit: const Unit('x', digits: 2, power: true),
                  onChanged: (v) => _set({
                    'adjust': {'zoom': v},
                  }),
                  onEnd: s.settle,
                ),
                Dial(
                  label: 'How much it moves',
                  value: num_(t.adjust['amount'], 1),
                  max: 1,
                  reset: 1,
                  onChanged: (v) => _set({
                    'adjust': {'amount': v},
                  }),
                  onEnd: s.settle,
                ),
                if (t.aurora == null) Toggle('Use the recorded speed', t.useSpeed, (v) => _set({'use_speed': v}), note: 'Recorded at about ${times(t.speed)}'),
                const Quiet('Make it keyframes to change it by hand.'),
                Wrap(
                  children: [
                    TextButton(onPressed: () => s.run('take_to_keys', {'id': t.id}), child: const Text('Make it keyframes')),
                    TextButton(onPressed: () => _rename(context), child: const Text('Rename')),
                    if (!front) TextButton(onPressed: () => s.run('take_front', {'id': t.id}), child: const Text('Put on top')),
                    TextButton(onPressed: () => s.run('take_delete', {'id': t.id}), child: const Text('Delete')),
                  ],
                ),
              ],
            ),
          ),
      ],
    ),
  );
}

class _Keys extends StatelessWidget {
  const _Keys(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Part('Keyframes', [
        if (m.keys.isEmpty)
          Quiet(
            m.takes.any((t) => t.enabled)
                ? 'Pause, drag the picture to correct the move at that moment, then Add keyframe${shortcut('K')}.'
                : 'Go to a moment, frame it by dragging, then Add keyframe${shortcut('K')}. The camera glides between keyframes.',
          ),
        if (onPhone) Found(s, 'keyframe', align: 0, child: KeyCard(s)),
        for (final (i, k) in onPhone ? const <(int, Json)>[] : m.keys.indexed)
          InkWell(
            onTap: () {
              s.seekPhoto(num_(k['f']));
              showDialog<void>(
                context: context,
                builder: (_) => KeysEditor(s, at: num_(k['f'])),
              );
            },
            child: Row(
              children: [
                Tooltip(
                  message: i == m.keys.length - 1 ? 'The last one' : 'To the next one: ${keyEases[k['ease']] ?? 'Smooth curve'}',
                  child: EaseIcon(k['ease'] as String?, last: i == m.keys.length - 1, color: Tone.twilight),
                ),
                const SizedBox(width: 8),
                Expanded(child: Text('Photo ${num_(k['f']).round() + 1}', style: const TextStyle(fontSize: 13))),
                Text('${num_(k['yaw']).round()}°, ${num_(k['pitch']).round()}°', style: quiet.merge(digits)),
                GoButton('Go to this keyframe', () => s.seekPhoto(num_(k['f']))),
                ListIcon(Icons.close, 'Delete', () => s.run('key_delete', {'f': k['f']})),
              ],
            ),
          ),
        const SizedBox(height: 6),
        if (!onPhone) Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            ValueListenableBuilder(valueListenable: s.status, builder: (_, _, _) => SmallButton(keyHere(s) ? 'Update keyframe' : 'Add keyframe', () => s.run('key_here'), icon: Icons.add)),
            if (m.keys.isNotEmpty) SmallButton('Edit all', () => showDialog<void>(context: context, builder: (_) => KeysEditor(s)), icon: Icons.edit_outlined),
            if (m.keys.length > 1)
              SmallButton('Remove all', () {
                final n = m.keys.length;
                s.edit({'keys': <Json>[]});
                s.notice.value = '$n keyframes removed. Undo brings them back.';
              }, icon: Icons.delete_outline),
          ],
        ),
        ValueListenableBuilder(
          valueListenable: s.snapBack,
          builder: (context, on, _) =>
              Toggle('Glide back to the move after looking', on, (v) => s.snapBack.value = v, note: 'Off: a change stays until you add a keyframe, play or move the playhead'),
        ),
      ]),
      const Divider(),
    ],
  );
}

/// Whether the playhead sits on a keyframe.
bool keyHere(Session s) {
  final f = s.status.value.photo;
  return s.model?.keys.any((k) => (num_(k['f']) - f).abs() < 0.5) ?? false;
}

class _View extends StatelessWidget {
  const _View(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) {
    final moves = m.takes.where((t) => t.enabled);
    // A move that takes over holds its ends too, so this view is seen nowhere.
    if (moves.any((t) => t.join == 'replace')) return const Part('View', [Quiet('A recorded move is in charge. Turn or zoom it in its card above.')]);
    // Flat photos end at their sides.
    final (side, up) = m.is360 ? (180.0, 180.0) : (m.photoFov / 2, m.photoFov / 2);
    return Part('View', [
      if (moves.isNotEmpty) const Quiet('Moves are added to this view.') else if (m.keys.isNotEmpty) const Quiet('Keyframes start from this view.'),
      if (!m.is360) const Quiet('Zoom in to have room to pan.'),
      Dial(
        label: 'Zoom',
        value: num_(m.view['fov']),
        min: 2,
        max: m.is360 ? 170 : m.photoFov,
        reset: m.is360 ? 80 : m.photoFov,
        unit: Unit.degrees,
        onChanged: (v) => s.edit({
          'view': {'fov': v},
        }, label: 'fov'),
        onEnd: s.settle,
      ),
      Dial(
        label: 'Direction',
        value: num_(m.view['yaw']),
        min: -side,
        max: side,
        reset: 0,
        unit: Unit.degrees,
        onChanged: (v) => s.edit({
          'view': {'yaw': v},
        }, label: 'yaw'),
        onEnd: s.settle,
      ),
      Dial(
        label: 'Height',
        value: num_(m.view['pitch']),
        min: -up,
        max: up,
        reset: m.is360 ? 10 : 0,
        unit: Unit.degrees,
        onChanged: (v) => s.edit({
          'view': {'pitch': v},
        }, label: 'pitch'),
        onEnd: s.settle,
      ),
    ]);
  }
}

/// How many of the photos are in no picture of the video, 0 to 1, at [rate] photos and [fps]
/// pictures a second. A picture shows one moment, made of the photos around it.
double skipped(double rate, String blend, [int fps = 30]) {
  // Eight at most go into one picture.
  if (blend == 'all') return math.max(0, 1 - 8 * fps / math.max(1, rate));
  const pictures = 600;
  final seen = <int>{};
  for (var k = 0; k < pictures; k++) {
    final at = k * rate / fps;
    final i = at.floor();
    seen.add(i);
    if (blend != 'hold' && at - i > 0.01) seen.add(i + 1);
    // A motion trail holds on to the four before.
    if (blend == 'trail') seen.addAll([for (var d = 1; d < 5; d++) i - d]);
  }
  return math.max(0, 1 - seen.length / (pictures * rate / fps));
}

/// The same in words, or null when next to none are.
String? skippedText(double share) {
  if (share < 0.08) return null;
  final words = {0.1: '1 in 10 photos is', 0.2: '1 in 5 photos is', 0.25: '1 in 4 photos is', 1 / 3: '1 in 3 photos is', 0.5: 'half the photos are', 2 / 3: '2 in 3 photos are', 0.75: '3 in 4 photos are', 0.8: '4 in 5 photos are', 0.9: '9 in 10 photos are'};
  final near = words.keys.reduce((a, b) => (a - share).abs() <= (b - share).abs() ? a : b);
  return 'At this speed about ${words[near]} skipped.';
}

class _Pace extends StatelessWidget {
  const _Pace(this.s, this.m);
  final Session s;
  final Model m;
  static const _lengths = [7, 15, 30, 60, 90];
  static bool get phone => onPhone;
  @override
  Widget build(BuildContext context) {
    // How long and how short a video of these photos can be. The engine may say it itself.
    final all = m.duration * m.rate;
    final shortest = num_(m.raw['shortest'], all / 240), longest = num_(m.raw['longest'], 3600);
    final lengths = [for (final v in _lengths) if (v >= shortest - 0.05) v];
    final fastest = math.max(2.1, all / math.max(0.01, shortest));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Length of the video', [
          // On a computer the usual lengths are one click away; a phone has them in the field's menu.
          if (!phone) ...[
            Choice<int>(
              {for (final v in lengths) v: '$v s'},
              lengths.firstWhere((v) => (m.duration - v).abs() < 0.05, orElse: () => 0),
              (v) => s.edit({
                'pace': {'length': v},
              }),
            ),
            const SizedBox(height: 8),
          ],
          Row(
            children: [
              SizedBox(
                width: phone ? 140 : 104,
                child: NumberField(
                  label: 'Length in seconds',
                  value: m.duration,
                  digits: 1,
                  suffix: 's',
                  presets: phone ? {for (final v in lengths) v.toDouble(): '$v seconds'} : {},
                  onDone: (v) => s.edit({
                    'pace': {'length': v.clamp(0.2, math.max(0.2, longest))},
                  }),
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Text('${m.rate.toStringAsFixed(1)} photos a second', style: TextStyle(fontSize: 13, color: Tone.fog).merge(digits)),
              ),
            ],
          ),
          if (shortest > 1 && m.duration <= shortest + 0.05) const Quiet('It can\'t be shorter with this many photos.'),
          Dial(
            label: 'Photos per second',
            value: log2(m.rate),
            min: 1,
            max: log2(fastest),
            reset: log2(30) <= log2(fastest) ? log2(30) : null,
            unit: const Unit('', digits: 1, power: true),
            onChanged: (v) => s.edit({
              'pace': {'rate': exp2(v)},
            }, label: 'pace'),
            onEnd: s.settle,
          ),
          if (m.rate < 12) const Quiet('Few photos for this length. It may look choppy. Flow blending helps.'),
          if (skippedText(skipped(m.rate, m.edit['blend'] as String, exportFps)) case final text?) Quiet(text),
        ]),
        const Divider(),
      ],
    );
  }
}

/// Ready-made curves: position within the section and speed.
const speedPresets = <String, List<(double, double)>>{
  'Slow middle': [(0, 2), (0.35, 0.4), (0.65, 0.4), (1, 2)],
  'Fast middle': [(0, 0.6), (0.35, 3), (0.65, 3), (1, 0.6)],
  'Ramp up': [(0, 0.5), (1, 3)],
  'Ramp down': [(0, 3), (1, 0.5)],
  'Rush and rest': [(0, 3), (0.2, 0.5), (0.4, 3), (0.6, 0.5), (0.8, 3), (1, 0.5)],
};

class _Speed extends StatelessWidget {
  const _Speed(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) {
    final on = m.speed['enabled'] as bool;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Speed changes', [
          Toggle('Use the Timing lane', on, (v) {
            final empty = (m.speed['points'] as List).isEmpty;
            s.edit({
              'speed': {
                'enabled': v,
                if (v && empty)
                  'points': [
                    {'f': m.from, 'speed': 1},
                    {'f': m.to - 1, 'speed': 1},
                  ],
              },
            });
          }),
          if (on) Quiet(onPhone ? 'Tap a point in the lane, or move the playhead. The first point also counts before it, the last one to the end.' : 'Drag points in the Timing lane. Double-click adds one, right-click shows more. The first point also counts before it, the last one to the end.'),
          const SizedBox(height: 6),
          if (!onPhone)
            SmallButton('Edit the points', () => showDialog<void>(context: context, builder: (_) => TimingEditor(s)), icon: Icons.edit_outlined)
          else if (on)
            Found(s, 'point', align: 0, child: PointCard(s)),
          const SizedBox(height: 6),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final e in speedPresets.entries)
                SmallButton(e.key, () {
                  final n = m.to - 1 - m.from;
                  s.edit({
                    'speed': {
                      'enabled': true,
                      'points': [
                        for (final (x, v) in e.value) {'f': m.from + n * x, 'speed': v},
                      ],
                    },
                  });
                }),
            ],
          ),
          if (on)
            Toggle(
              'Stay at each speed, then glide',
              m.speed['steps'] as bool,
              (v) => s.edit({
                'speed': {'steps': v},
              }),
            ),
        ]),
        const Divider(),
      ],
    );
  }
}

class _Music extends StatefulWidget {
  const _Music(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_Music> createState() => _MusicState();
}

/// How the song drives the speed.
const musicModes = {
  'rush': ('Rush', 'Goes to its speed on each beat, and back.'),
  'pulse': ('Pulse', 'A short kick on each beat, however far away the next one is.'),
  'steps': ('Switch', 'Two speeds taking turns, in blocks.'),
  'stairs': ('Stairs', 'A step further on each beat, then from the start.'),
  'build': ('Build up', 'More and more up to the beat, then it lets go.'),
  'wave': ('Wave', 'Glides up to each beat and down between them.'),
  'stop': ('Stop', 'Holds back on the beat, and goes on.'),
  'loud': ('Loudness', 'Goes along with how loud the song is.'),
  'tempo': ('Pace of the beats', 'Goes along with how close the beats come.'),
};

class _MusicState extends State<_Music> {
  Session get s => widget.s;
  Model get m => widget.m;
  ScrollPosition? _scroll;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _scroll?.removeListener(_scrolled);
    _scroll = Scrollable.maybeOf(context)?.position?..addListener(_scrolled);
  }

  @override
  void dispose() {
    _scroll?.removeListener(_scrolled);
    final s = this.s;
    WidgetsBinding.instance.addPostFrameCallback((_) => s.nearSong.value = false);
    super.dispose();
  }

  /// Where things are is known only once the list was laid out again.
  void _scrolled() => WidgetsBinding.instance.addPostFrameCallback((_) => _near());

  /// Whether most of the panel is about the song.
  void _near() {
    if (!mounted || !onPhone) return;
    final (me, list) = (context.findRenderObject(), _scroll?.context.storageContext.findRenderObject());
    if (me is! RenderBox || list is! RenderBox || !me.hasSize || !list.hasSize) return;
    s.nearSong.value = m.music['path'] != null && me.localToGlobal(Offset.zero, ancestor: list).dy < list.size.height * 0.5;
  }

  Future<void> _pick() async {
    final f = await pickFile('Music', const ['mp3', 'm4a', 'aac', 'wav', 'aif', 'aiff', 'flac', 'ogg', 'oga', 'opus'], const ['audio/*']);
    if (f != null) s.tool('song', 'Finding the beats', {'path': f});
  }

  void _set(Json v, {bool end = false}) {
    s.edit({'music': v}, label: 'music');
    if (end) s.settle();
  }

  void _beat(Json v, {bool end = false}) => _set({'beat': v}, end: end);
  void _find(Json v, {bool end = false}) => _set({'find': v}, end: end);

  static String _early(double v) => v.abs() < 0.005 ? 'On the beat' : '${v.abs().toStringAsFixed(2)} s ${v > 0 ? 'early' : 'late'}';

  /// A number out of a few, or typed.
  Widget _number(String tip, double now, List<double> some, String Function(double) show, ValueChanged<double> set, {String? ask, int digits = 0, String? suffix, double times = 1}) => Combo<double>(
    tip: tip,
    label: Text(show(now), style: digitsAt13),
    lines: [
      for (final v in some) (value: v, child: Text(show(v)), on: (v - now).abs() < 0.004 * math.max(1, now.abs())),
      if (ask != null) (value: double.nan, child: Text(ask), on: false),
    ],
    onPicked: (v) async {
      if (!v.isNaN) return set(v);
      final typed = await askNumber(context, tip, now * times, digits: digits, suffix: suffix);
      if (typed != null && typed > 0) set(typed / times);
    },
  );
  Widget _one(String tip, String now, Map<String, String> all, ValueChanged<String> set, {String? says}) => Combo<String>(
    tip: tip,
    label: Text(says ?? all[now] ?? now, style: digitsAt13),
    lines: [for (final e in all.entries) (value: e.key, child: Text(e.value), on: e.key == now)],
    onPicked: set,
  );
  static Widget _line(List<Widget> all) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Wrap(spacing: 6, runSpacing: 6, children: all),
  );

  @override
  Widget build(BuildContext context) {
    WidgetsBinding.instance.addPostFrameCallback((_) => _near());
    final song = m.music['path'] as String?;
    if (song == null) {
      return Part('Music', [
        const Quiet('Plays a song with the video, here and in the export, and can cut the speed to its beat.'),
        SmallButton('Choose a song', _pick, icon: Icons.music_note),
      ]);
    }
    final long = (m.music['loud'] as List? ?? const []).length / 10;
    return Part('Music', [
      Row(
        children: [
          Expanded(
            child: Text(song.split(RegExp(r'[/\\]')).last, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
          ),
          ListIcon(
            Icons.close,
            'Remove the song',
            () => s.edit({
              'music': {'path': null, 'beats': <double>[], 'loud': <double>[], 'wave': <double>[], 'rise': <double>[], 'offset': 0, 'follow': false},
              if (_follows) ..._letGo,
            }),
          ),
        ],
      ),
      if (m.raw['song_gone'] == true) ...[
        Text('The song is not where it was.', style: TextStyle(fontSize: 13, color: Tone.brake)),
        const SizedBox(height: 6),
        SmallButton('Choose a song', _pick, icon: Icons.music_note),
      ],
      SongStrip(s, m),
      ..._beats(),
      Dial(
        label: 'Start in the song',
        value: num_(m.music['offset']),
        max: long > 2 ? long - 1 : 180,
        reset: 0,
        unit: const Unit(' s', digits: 1),
        show: clock,
        onChanged: (v) => _set({'offset': v}),
        onEnd: s.settle,
      ),
      Dial(label: 'How loud', value: num_(m.music['volume'], 1), reset: 1, onChanged: (v) => _set({'volume': v}), onEnd: s.settle),
      Toggle(
        'Leave the song out of the export',
        m.music['mute'] as bool,
        (v) => s.edit({
          'music': {'mute': v},
        }),
        note: 'For adding it later in another app',
      ),
      const SizedBox(height: 8),
      ..._speed(),
    ]);
  }

  bool get _follows => m.music['follow'] == true;

  /// The lane the song made goes off with it. Its points stay, for whoever wants to keep them.
  static const _letGo = {
    'speed': {'enabled': false},
  };

  /// How the beats become speed.
  List<Widget> _speed() {
    final auto = _follows;
    final lane = m.speed['enabled'] == true && (m.speed['points'] as List).isNotEmpty;
    final b = m.music['beat'] as Json;
    final mode = musicModes.containsKey(b['mode']) ? b['mode'] as String : 'rush';
    final every = (b['every'] as num).toInt(), first = (b['first'] as num).toInt();
    final slow = num_(b['slow'], 0.5), fast = num_(b['fast'], 5);
    double log2(double v) => math.log(math.max(0.02, v)) / math.ln2;
    double exp2(double v) => math.pow(2, v).toDouble();
    const secs = Unit(' s', digits: 2);
    Widget dial(String label, String key, double normal, {double min = 0, double max = 1, Unit unit = Unit.percent, String Function(double)? show}) =>
        Dial(label: label, value: num_(b[key], normal), min: min, max: max, reset: normal, unit: unit, show: show, onChanged: (v) => _beat({key: v}), onEnd: s.settle);
    final bursts = const ['rush', 'pulse', 'stop'].contains(mode), blocks = const ['steps', 'stairs'].contains(mode);
    // Either may be the faster one. Stop keeps them the other way round.
    final stop = mode == 'stop';
    final off = stop ? fast : slow, onBeat = stop ? slow : fast;
    final names = switch (mode) {
      'steps' => ('First speed', 'Second speed'),
      'stairs' => ('Speed of the first step', 'Speed of the last step'),
      'loud' => ('Speed where it is quiet', 'Speed where it is loud'),
      'tempo' => ('Speed with beats far apart', 'Speed with beats close together'),
      _ => ('Speed between beats', 'Speed on the beat'),
    };
    // Each step of the slider is as large to the eye.
    Widget speed(String label, String key) => Dial(
      label: label,
      value: log2(num_(b[key], 1)),
      min: log2(0.05),
      max: log2(50),
      reset: key == 'slow' ? -1 : log2(5),
      unit: const Unit('x', digits: 2, power: true),
      onChanged: (v) => _beat({key: exp2(v)}),
      onEnd: s.settle,
    );
    return [
      const Text('Speed from the song', style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
      Toggle('Keep it up to date', auto, (v) => s.edit({
        'music': {'follow': v},
      }), note: 'Every change to the song or here goes to the Timing lane'),
      if (!auto) ...[
        _line([
          SmallButton(lane ? 'Apply again' : 'Apply to the speed', () => s.run('apply_song'), icon: Icons.graphic_eq),
          if (lane) SmallButton('No speed changes', () => s.edit(_letGo)),
        ]),
        if (lane) const Quiet('The Timing lane is yours to change. Applying again replaces its points.'),
      ],
      const SizedBox(height: 6),
      _line([
        Combo<String>(
          tip: 'Settings to start from',
          label: Text('Start from', style: digitsAt13),
          lines: [for (final r in _recipes.entries) (value: r.key, child: Text(r.key), on: false)],
          onPicked: (v) => _beat({..._plainBeat, ..._recipes[v]!}, end: true),
        ),
        _one('What happens on the beat', mode, {for (final e in musicModes.entries) e.key: e.value.$1}, (v) => _beat({'mode': v}, end: true)),
        if (mode != 'loud') ...[
          Combo<int>(
            tip: 'Which beats count',
            label: Text(_nth(every), style: digitsAt13),
            lines: [for (final v in const [1, 2, 3, 4, 6, 8, 16, 32]) (value: v, child: Text(_nth(v)), on: v == every)],
            onPicked: (v) => _beat({'every': v, 'first': 0}, end: true),
          ),
          if (every > 1)
            Combo<int>(
              tip: 'The beat it begins on',
              label: Text('From beat ${first + 1}', style: digitsAt13),
              lines: [for (var v = 0; v < every; v++) (value: v, child: Text('From beat ${v + 1}'), on: v == first)],
              onPicked: (v) => _beat({'first': v}, end: true),
            ),
        ],
      ]),
      Quiet(musicModes[mode]!.$2),
      speed(names.$1, stop ? 'fast' : 'slow'),
      speed(names.$2, stop ? 'slow' : 'fast'),
      SmallButton('Swap the two', () => _beat({'slow': fast, 'fast': slow}, end: true), icon: Icons.swap_vert),
      if (mode == 'stairs') ...[
        Dial(label: 'Steps', value: num_(b['count'], 4), min: 2, max: 16, divisions: 14, reset: 4, unit: const Unit(''), onChanged: (v) => _beat({'count': v.round()}), onEnd: s.settle),
      ],
      if (mode == 'stairs') Toggle('Down again step by step', b['back'] == true, (v) => _beat({'back': v}, end: true)),
      if (bursts) dial(onBeat >= off ? 'Speeds up in' : 'Slows down in', 'rise', 0.08, unit: secs),
      if (bursts) dial(onBeat >= off ? 'Stays fast' : 'Stays slow', 'hold', 0.1, max: 2, unit: secs),
      if (mode == 'build') dial('Lets go in', 'hold', 0.1, max: 2, unit: secs),
      if (bursts) dial(mode == 'pulse' ? 'Length of the kick' : 'Way back, of the time to the next beat', 'burst', 0.7, max: 3),
      if (!blocks) dial('Curve', 'bend', 0, min: -1, show: (v) => v.abs() < 0.01 ? 'Even' : '${v > 0 ? 'Sharp' : 'Round'} ${(v.abs() * 100).round()}%'),
      if (!blocks && mode != 'loud' && mode != 'tempo') dial('Soft hits do less', 'strength', 0),
      if (!blocks && mode != 'loud' && mode != 'stop') dial('Loud parts do more', 'lift', 0),
      if (mode != 'loud' || num_(b['early']) != 0) dial('Early or late', 'early', 0, min: -1, unit: secs, show: _early),
    ];
  }

  static const _plainBeat = {'mode': 'rush', 'every': 1, 'first': 0, 'slow': 0.5, 'fast': 5.0, 'rise': 0.08, 'hold': 0.1, 'burst': 0.7, 'bend': 0.0, 'strength': 0.0, 'lift': 0.0, 'count': 4, 'back': false, 'early': 0.0};

  /// Settings that go well together.
  static const _recipes = <String, Json>{
    'Gentle': {'mode': 'wave', 'slow': 0.6, 'fast': 2.0, 'every': 2},
    'Punchy': {'slow': 0.5, 'fast': 8.0, 'rise': 0.05, 'hold': 0.12, 'burst': 0.6, 'bend': 0.4},
    'Spikes': {'slow': 1.0, 'fast': 20.0, 'rise': 0.03, 'hold': 0.13, 'burst': 0.3, 'bend': 0.5},
    'Drums': {'slow': 1.0, 'fast': 14.0, 'rise': 0.03, 'hold': 0.1, 'burst': 0.6, 'strength': 0.8},
    'Rise and drop': {'mode': 'loud', 'slow': 0.5, 'fast': 16.0, 'bend': -0.4},
    'Growing beat': {'mode': 'tempo', 'slow': 0.5, 'fast': 12.0, 'lift': 0.3},
    'Freeze and go': {'mode': 'stop', 'slow': 0.05, 'fast': 6.0, 'rise': 0.05, 'hold': 0.25, 'burst': 0.4},
  };

  static String _nth(int n) => switch (n) {
    1 => 'Every beat',
    2 => 'Every 2nd',
    3 => 'Every 3rd',
    _ => 'Every ${n}th',
  };

  /// Which frequencies are listened to, by what lives there.
  static const _ranges = <String, (double, double)>{
    'Everything': (30, 16000),
    'Kick drum': (30, 100),
    'Drums and bass': (30, 150),
    'Guitar and piano': (150, 1200),
    'Voices and melody': (200, 4000),
    'Snare and claps': (1500, 7000),
    'Hi-hats': (6000, 16000),
  };
  static String _hz(double v) => v < 1000 ? '${v.round()} Hz' : '${(v / 1000).toStringAsFixed(v < 10000 ? 1 : 0)} kHz';

  /// The user's own frequencies are being set.
  bool _ownRange = false;

  /// How the beats are found.
  List<Widget> _beats() {
    final f = m.music['find'] as Json;
    final hits = f['hits'] == true;
    final own = num_(f['own']);
    final way = own > 0 ? 'own' : (hits ? 'hits' : 'even');
    final tempo = f['tempo'] as List, range = f['range'] as List;
    final (low, high) = (num_(range[0], 30), num_(range[1], 16000));
    final from = num_(m.music['offset']);
    // What counts is the part of the song under the video.
    final at = [
      for (final b in m.music['beats'] as List)
        if (num_(b) >= from && num_(b) <= from + m.duration) num_(b),
    ];
    final what = way == 'hits' ? 'hit' : 'beat';
    var found = switch (at.length) {
      0 => 'No ${way == 'even' ? 'even beat' : '${what}s'} in this part of the song',
      1 => '1 $what in this part of the song',
      final n => '$n ${what}s in this part of the song',
    };
    if (at.length > 4 && way == 'even') {
      final gaps = [for (var i = 1; i < at.length; i++) at[i] - at[i - 1]]..sort();
      found += ', ${(60 / gaps[gaps.length ~/ 2]).round()} a minute';
    }
    if ((m.music['wave'] as List? ?? const []).isEmpty) found = 'Finding the beats';
    final named = _ranges.entries.where((e) => (e.value.$1 - low).abs() < 1 && (e.value.$2 - high).abs() < 1).firstOrNull?.key;
    final name = _ownRange ? null : named;
    void set(double a, double b) => _find({
      'range': [a, math.max(a * 1.2, b)],
    }, end: true);
    return [
      Quiet(found),
      _line([
        _one('How beats are found', way, const {'hits': 'Every hit', 'even': 'Even beat', 'own': 'My own tempo'}, (v) => _find({'hits': v == 'hits', 'own': v == 'own' ? 120 : 0}, end: true)),
        if (way == 'hits') _number('Seconds between two hits at least', num_(f['apart'], 0.25), const [0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 4], (v) => '${v.toStringAsFixed(2)} s apart', (v) => _find({'apart': v}, end: true), ask: 'Another time', digits: 2, suffix: 's'),
        if (way == 'even')
          Combo<(double, double)>(
            tip: 'Between how many beats a minute',
            label: Text('${num_(tempo[0]).round()} to ${num_(tempo[1]).round()} a minute', style: digitsAt13),
            lines: [
              for (final (a, b, t) in const [(60.0, 180.0, 'Any'), (40.0, 80.0, 'Slow'), (70.0, 130.0, 'Middle'), (110.0, 200.0, 'Fast'), (160.0, 240.0, 'Very fast')])
                (value: (a, b), child: Text('$t, ${a.round()} to ${b.round()}'), on: a == num_(tempo[0]) && b == num_(tempo[1])),
            ],
            onPicked: (v) => _find({
              'tempo': [v.$1, v.$2],
            }, end: true),
          ),
        if (way == 'own') ...[
          _number('Beats a minute', own, const [30, 60, 80, 90, 100, 110, 120, 128, 140, 160], (v) => '${_plain(v)} a minute', (v) => _find({'own': v}, end: true), ask: 'Another tempo', digits: 1),
          _number('Beats a second, in hertz', own / 60, const [0.25, 0.5, 1, 1.5, 2, 3, 4], (v) => '${_plain(v)} Hz', (v) => _find({'own': v * 60}, end: true), ask: 'Another number', digits: 2, suffix: 'Hz'),
        ],
        _one('Which sounds are listened to', name ?? 'own', {for (final e in _ranges.entries) e.key: '${e.key}, ${_hz(e.value.$1)} to ${_hz(e.value.$2)}', 'own': 'My own frequencies'}, (k) {
          setState(() => _ownRange = k == 'own');
          if (k != 'own') set(_ranges[k]!.$1, _ranges[k]!.$2);
        }, says: name ?? 'My own'),
        if (name == null) ...[
          _number('The lowest frequency', low, const [30, 60, 100, 200, 500, 1000, 2000, 5000], (v) => 'From ${_hz(v)}', (v) => set(v, high), ask: 'Another frequency', suffix: 'Hz'),
          _number('The highest frequency', high, const [100, 200, 500, 1000, 2000, 4000, 8000, 16000], (v) => 'To ${_hz(v)}', (v) => set(math.min(low, v / 1.2), v), ask: 'Another frequency', suffix: 'Hz'),
        ],
      ]),
      if (way != 'own') Dial(label: 'How soft a hit may be', value: num_(f['sense'], 0.5), reset: 0.5, onChanged: (v) => _find({'sense': v}), onEnd: s.settle),
      Quiet(way == 'own' ? 'Your tempo runs through the whole song, placed where it meets most hits.' : 'The green bars in the song are the hits. Those over the line count.'),
    ];
  }

  static String _plain(double v) => v.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');
}

/// The part of the song under the video: its sound, what is hit, the beats, and the playhead.
/// Dragging it moves the song.
class SongStrip extends StatelessWidget {
  const SongStrip(this.s, this.m, {super.key});
  final Session s;
  final Model m;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, c) => Semantics(
      label: 'The song under the video. Drag to move it.',
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeLeftRight,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onHorizontalDragUpdate: (d) {
            final long = (m.music['loud'] as List? ?? const []).length / 10;
            final now = num_(s.model!.music['offset']);
            s.edit({
              'music': {'offset': (now - d.delta.dx / c.maxWidth * m.duration).clamp(0.0, math.max(0.0, long - 1))},
            }, label: 'music');
          },
          onHorizontalDragEnd: (_) => s.settle(),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: SizedBox(
              height: 64,
              width: double.infinity,
              child: ValueListenableBuilder(
                valueListenable: s.status,
                builder: (context, st, _) => CustomPaint(painter: _SongPaint(m, st.t)),
              ),
            ),
          ),
        ),
      ),
    ),
  );
}

class _SongPaint extends CustomPainter {
  _SongPaint(this.m, this.t);
  final Model m;
  final double t;

  @override
  void paint(Canvas canvas, Size size) {
    final (w, h) = (size.width, size.height);
    canvas.drawRRect(RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(4)), Paint()..color = Tone.dusk);
    canvas.clipRect(Offset.zero & size);
    final from = num_(m.music['offset']), long = math.max(0.1, m.duration);
    double x(double at) => (at - from) / long * w;
    // The sound above, what is hit below. Both 20 times a second.
    final wave = m.music['wave'] as List? ?? const [], rise = m.music['rise'] as List? ?? const [];
    final split = h * 0.42;
    double top(List<dynamic> l, double p) {
      final a = ((from + p / w * long) * 20).floor(), b = ((from + (p + 3) / w * long) * 20).ceil();
      var v = 0.0;
      for (var i = math.max(0, a); i < math.min(l.length, math.max(b, a + 1)); i++) {
        v = math.max(v, num_(l[i]));
      }
      return v;
    }

    final need = hitNeed(m);
    final low = h - split - 6;
    final sound = Paint()..color = Tone.twilight.withValues(alpha: 0.6);
    for (var p = 0.0; p < w; p += 3) {
      // Soft parts are drawn larger than they are, or they could not be seen.
      final k = 1 + (split - 4) * math.sqrt(top(wave, p));
      canvas.drawRect(Rect.fromLTWH(p, 2 + (split - k) / 2, 2, k), sound);
      final v = top(rise, p);
      if (v > 0.01) canvas.drawRect(Rect.fromLTWH(p, h - low * v, 2, low * v), Paint()..color = Tone.aurora.withValues(alpha: v >= need ? 0.9 : 0.35));
    }
    final line = Paint()..color = Tone.fog.withValues(alpha: 0.7);
    for (var p = 0.0; p < w; p += 7) {
      canvas.drawLine(Offset(p, h - low * need), Offset(p + 3, h - low * need), line);
    }
    final follow = m.music['follow'] == true;
    // The beats that change the speed stand out from the rest.
    for (final (i, at) in (m.music['beats'] as List).indexed) {
      final o = x(num_(at));
      if (o < 0 || o > w) continue;
      final used = follow && beatCounts(m, i);
      canvas.drawLine(Offset(o, 0), Offset(o, used ? h : 7), Paint()
        ..color = used ? Tone.lamp : Tone.snow
        ..strokeWidth = used ? 1.4 : 1.4);
    }
    final now = t / long * w;
    canvas.drawLine(Offset(now, 0), Offset(now, h), Paint()
      ..color = Tone.snow
      ..strokeWidth = 1.5);
  }

  @override
  bool shouldRepaint(_SongPaint o) => o.t != t || !identical(o.m, m);
}

/// Starting points for the colours.
const looks = <String, Json>{
  'Natural': {'exposure': 0, 'contrast': 0, 'saturation': 0, 'warmth': 0, 'tint': 0, 'shadows': 0},
  'Clear night': {'exposure': 0.3, 'contrast': 0.25, 'saturation': 0.15, 'warmth': -0.15, 'tint': 0, 'shadows': -0.1},
  'Aurora': {'exposure': 0.4, 'contrast': 0.2, 'saturation': 0.35, 'warmth': -0.1, 'tint': -0.05, 'shadows': 0.1},
  'Golden': {'exposure': 0.1, 'contrast': 0.1, 'saturation': 0.15, 'warmth': 0.4, 'tint': 0.05, 'shadows': 0.15},
  'Soft': {'exposure': 0.1, 'contrast': -0.2, 'saturation': -0.15, 'warmth': 0.05, 'tint': 0, 'shadows': 0.3},
  'Black and white': {'exposure': 0.1, 'contrast': 0.3, 'saturation': -1, 'warmth': 0, 'tint': 0, 'shadows': 0},
};

class _Look extends StatelessWidget {
  const _Look(this.s, this.m);
  final Session s;
  final Model m;

  Future<void> _lut() async {
    final f = await pickFile('Colour table', const ['cube'], const ['*/*']);
    if (f != null)
      s.edit({
        'look': {'lut': f, 'lut_amount': 1},
      });
  }

  /// The look the sliders are on, if any.
  String _current(Json l) {
    bool same(Json? o) => o != null && ['exposure', 'contrast', 'saturation', 'warmth', 'tint', 'shadows'].every((k) => (num_(l[k]) - num_(o[k])).abs() < 0.005);
    if (same(s.autoLook)) return 'Auto';
    for (final e in looks.entries) {
      if (same(e.value)) return e.key;
    }
    return '';
  }

  /// Colours worked out from photos across the night, as one step that undo takes back.
  Future<void> _auto() async {
    try {
      final r = await s.engine.callSlow('auto_look');
      if (r is Map) {
        s.autoLook = r.cast<String, dynamic>();
        s.edit({'look': s.autoLook}, label: 'Auto colour');
        s.settle();
      }
    } on EngineError catch (e) {
      s.notice.value = e.message;
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = m.look;
    Widget dial(String name, String key, double range) => Dial(
      label: name,
      value: num_(l[key]),
      min: -range,
      max: range,
      reset: 0,
      unit: key == 'exposure' ? const Unit(' stops', digits: 1) : const Unit('', of: 100),
      show: (v) => key == 'exposure' ? '${v >= 0 ? '+' : ''}${v.toStringAsFixed(1)} stops' : '${v >= 0 ? '+' : ''}${(v * 100).round()}',
      onChanged: (v) => s.edit({
        'look': {key: v},
      }, label: key),
      onEnd: s.settle,
    );
    final lut = l['lut'] as String?;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Colour', [
          ColourHistogram(s, l),
          const SizedBox(height: 8),
          // Auto is worked out from the photos; the others are fixed looks.
          Choice<String>({'Auto': 'Auto', for (final k in looks.keys) k: k}, _current(l), (v) => v == 'Auto' ? _auto() : s.edit({'look': looks[v]}), again: const {'Auto'}),
          const SizedBox(height: 4),
          dial('Exposure', 'exposure', 3),
          dial('Contrast', 'contrast', 1),
          dial('Shadows', 'shadows', 1),
          dial('Colour strength', 'saturation', 1),
          dial('Warmth', 'warmth', 1),
          dial('Green to pink', 'tint', 1),
        ]),
        const Divider(),
        Part('Colour table', [
          if (lut == null) ...[
            const Quiet('Uses a .cube file from another editing program.'),
            SmallButton('Choose a file', _lut),
          ] else ...[
            Row(
              children: [
                Expanded(
                  child: Text(lut.split(RegExp(r'[/\\]')).last, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
                ),
                ListIcon(
                  Icons.close,
                  'Remove',
                  () => s.edit({
                    'look': {'lut': null},
                  }),
                ),
              ],
            ),
            Dial(
              label: 'Amount',
              value: num_(l['lut_amount']),
              reset: 1,
              onChanged: (v) => s.edit({
                'look': {'lut_amount': v},
              }, label: 'lut'),
              onEnd: s.settle,
            ),
          ],
        ]),
      ],
    );
  }
}

/// Star trails: how they build, which lights leave them, and where.
class _Stars extends StatelessWidget {
  const _Stars(this.s, this.fx, this.set);
  final Session s;
  final Json fx;
  final void Function(Json v, [String? label]) set;

  @override
  Widget build(BuildContext context) {
    final n = num_(fx['star_trails']).round();
    final growing = fx['trail_growing'] == true;
    final mode = n == 0 ? 'off' : (growing ? 'growing' : 'comet');
    final bright = ((fx['trail_bright'] as List?) ?? const [0.0, 1.0]).map((v) => num_(v).toDouble()).toList();
    Widget dial(
      String label,
      String key,
      double value, {
      double min = 0,
      double max = 1,
      double? reset,
      int? divisions,
      Unit unit = Unit.percent,
      String Function(double)? show,
      Json Function(double)? patch,
    }) => Dial(
      label: label,
      value: value,
      min: min,
      max: max,
      reset: reset,
      divisions: divisions,
      unit: unit,
      show: show,
      onChanged: (v) => set(patch?.call(v) ?? {key: v}, 'trails'),
      onEnd: s.settle,
    );
    return Part('Stars', [
      Choice<String>(
        key: const ValueKey('trail-mode'),
        const {'off': 'Off', 'comet': 'Comet', 'growing': 'Growing'},
        mode,
        (v) => set({'star_trails': v == 'off' ? 0 : (n == 0 ? 40 : n), 'trail_growing': v == 'growing'}),
      ),
      if (n > 0) ...[
        Quiet(growing ? 'Trails keep building from the start, then hold.' : 'Each star leaves a tail that fades behind it.'),
        dial(
          'Length',
          'star_trails',
          n.toDouble(),
          min: 2,
          max: 500,
          reset: 40,
          unit: Unit.photos,
          show: (v) => growing ? 'Builds over ${v.round()} photos' : '${v.round()} photos long',
          patch: (v) => {'star_trails': v.round()},
        ),
        dial(
          'Dimmest light',
          'trail_bright',
          bright[0],
          reset: 0,
          show: (v) => v <= 0 ? 'Any' : '${(v * 100).round()}%',
          patch: (v) => {
            'trail_bright': [v, bright[1] < v ? v : bright[1]],
          },
        ),
        dial(
          'Brightest light',
          'trail_bright',
          bright[1],
          reset: 1,
          show: (v) => v >= 1 ? 'Any' : '${(v * 100).round()}%',
          patch: (v) => {
            'trail_bright': [bright[0] > v ? v : bright[0], v],
          },
        ),
        dial(
          'Star size',
          'trail_size',
          num_(fx['trail_size'], 1).toDouble(),
          reset: 1,
          unit: const Unit(' px', of: 30, from: 2),
          show: (v) => v >= 1 ? 'Anything' : (v < 0.1 ? 'Small points' : 'Up to ${(2 + 30 * v).round()} px'),
        ),
        const Quiet('Smaller keeps the aurora and clouds as they are; Anything lets them pile up too.'),
        Choice<bool>(const {true: 'Sky only', false: 'Everywhere'}, fx['trail_sky'] != false, (v) => set({'trail_sky': v})),
        dial('Trail brightness', 'trail_boost', num_(fx['trail_boost'], 1).toDouble(), min: 0.5, max: 3, reset: 1),
        dial(
          'Fade in',
          'trail_ease',
          num_(fx['trail_ease']).toDouble(),
          max: 200,
          reset: 0,
          unit: Unit.photos,
          show: (v) => v < 1 ? 'Off' : 'Over ${v.round()} photos',
          patch: (v) => {'trail_ease': v.round()},
        ),
      ],
    ]);
  }
}

class _Effects extends StatelessWidget {
  const _Effects(this.s, this.m);
  final Session s;
  final Model m;

  @override
  Widget build(BuildContext context) {
    final fx = m.fx;
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Stars(s, fx, set),
        const Divider(),
        Part('Clean up', [
          Dial(
            label: 'Less noise',
            value: num_(fx['denoise']),
            max: 6,
            divisions: 6,
            reset: 0,
            unit: const Unit(' photos', of: 2, from: 1),
            show: (v) => v < 1 ? 'Off' : 'Averages ${v.round() * 2 + 1} photos',
            onChanged: (v) => set({'denoise': v.round()}, 'denoise'),
            onEnd: s.settle,
          ),
          Toggle('Remove people and cars passing by', fx['remove_passing'] as bool, (v) => set({'remove_passing': v}), note: 'Only below the horizon'),
          if (fx['remove_passing'] == true) ...[
            Dial(
              label: 'Removes what stays less than',
              value: num_(fx['passing_reach'], 3),
              min: 2,
              max: 7,
              divisions: 5,
              reset: 3,
              unit: const Unit(' photos', from: 1),
              onChanged: (v) => set({'passing_reach': v.round()}, 'passing'),
              onEnd: s.settle,
            ),
            Dial(
              label: 'Sensitivity',
              value: num_(fx['passing_sensitivity'], 0.5),
              reset: 0.5,
              onChanged: (v) => set({'passing_sensitivity': v}, 'passing'),
              onEnd: s.settle,
            ),
          ],
        ]),
        if (m.is360) ...[
          const Divider(),
          _Mount(s, fx),
        ] else if (fx['remove_passing'] == true || num_(fx['star_trails']) > 0 && fx['trail_sky'] != false) ...[
          const Divider(),
          Part('Horizon', [
            _skyEnds(s, m),
            const Quiet('Star trails stay above it, and people and cars are removed below it.'),
          ]),
        ],
      ],
    );
  }
}

/// A text field that shows what the project has. What is typed goes into the project, and what
/// changes there by itself, as by Undo, comes back into the field.
class ProjectField extends StatefulWidget {
  const ProjectField(this.s, this.text, this.onChanged, {super.key, required this.decoration, this.same, this.style = const TextStyle(fontSize: 13), this.lines = 1});
  final Session s;
  final String text;
  final ValueChanged<String> onChanged;

  /// Whether what is typed means what the project has, though it is written differently.
  final bool Function(String typed)? same;
  final InputDecoration decoration;
  final TextStyle style;

  /// More than one leaves Enter for new lines.
  final int lines;
  @override
  State<ProjectField> createState() => _ProjectFieldState();
}

class _ProjectFieldState extends State<ProjectField> {
  late final _c = TextEditingController(text: widget.text);

  /// The project has not answered yet. An older text coming back meanwhile is no news.
  bool _sent = false;

  @override
  void didUpdateWidget(ProjectField old) {
    super.didUpdateWidget(old);
    if (widget.text == _c.text || (widget.same?.call(_c.text) ?? false)) {
      _sent = false;
    } else if (!_sent && widget.text != old.text) {
      _c.text = widget.text;
    }
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _c,
    style: widget.style,
    minLines: widget.lines > 1 ? 2 : null,
    maxLines: widget.lines,
    decoration: widget.decoration,
    onChanged: (v) {
      _sent = true;
      widget.onChanged(v);
    },
    onEditingComplete: widget.lines > 1
        ? null
        : () {
            widget.s.settle();
            FocusManager.instance.primaryFocus?.unfocus();
          },
  );
}

/// The clock, the place and the moon, drawn on the picture.
class _Overlay extends StatefulWidget {
  const _Overlay(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_Overlay> createState() => _OverlayState();
}

class _OverlayState extends State<_Overlay> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => widget.s.arranging.value = true);
  }

  @override
  void dispose() {
    final s = widget.s;
    WidgetsBinding.instance.addPostFrameCallback((_) => s.arranging.value = false);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final (s, fx) = (widget.s, widget.m.fx);
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    final (clock, moon) = (fx['clock'] == true, fx['moon'] == true);
    // The clock and the place are one block of words.
    final words = clock || '${fx['place'] ?? ''}'.trim().isNotEmpty;
    final moonAt = (fx['moon_at'] as String?) ?? 'bottom_left', clockAt = (fx['clock_at'] as String?) ?? 'bottom_left';
    // The moon goes with them while both are meant for the same spot.
    final together = words && fx['moon_xy'] == null && moonAt == clockAt;
    final info = (fx['info'] as List?)?.isNotEmpty == true;
    final font = _FontRow(s, '${fx['clock_font'] ?? ''}');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('On the picture', [
          Toggle('Clock', clock, (v) => set({'clock': v}), note: 'The time the camera wrote in each photo'),
          if (clock) _Clock(s, widget.m),
          const SizedBox(height: 6),
          ProjectField(
            s,
            '${fx['place'] ?? ''}',
            (v) => set({'place': v}, 'place'),
            decoration: const InputDecoration(labelText: 'Place', isDense: true, border: OutlineInputBorder()),
          ),
          if (words) ...[
            Dial(
              label: clock ? 'Time size' : 'Size',
              value: num_(fx['clock_size'], 1),
              min: 0.2,
              max: 6,
              reset: 1,
              onChanged: (v) => set({'clock_size': v}, 'clock size'),
              onEnd: s.settle,
            ),
            if (clock)
              Dial(
                label: 'Date size',
                value: num_(fx['date_size'], 0.38),
                min: 0.15,
                max: 1,
                reset: 0.38,
                unit: const Unit('% of the time', of: 100),
                onChanged: (v) => set({'date_size': v}, 'date size'),
                onEnd: s.settle,
              ),
            const SizedBox(height: 6),
            Text('Position', style: Theme.of(context).textTheme.bodySmall),
            const SizedBox(height: 4),
            Choice<String>(spots, fx['clock_xy'] != null ? '' : clockAt, (v) => set({'clock_at': v, 'clock_xy': null, if (together) 'moon_at': v})),
            const SizedBox(height: 6),
            font,
          ],
          const SizedBox(height: 4),
          Toggle('Moon phase', moon, (v) => set({'moon': v})),
          if (moon) ...[
            const Text('Moon goes', style: TextStyle(fontSize: 13)),
            const SizedBox(height: 4),
            Choice<String>(
              {if (words) 'with': clock ? 'With the clock' : 'With the place', for (final e in spots.entries) e.key: e.value},
              fx['moon_xy'] != null ? '' : (together ? 'with' : moonAt),
              (v) => set({'moon_at': v == 'with' ? clockAt : v, 'moon_xy': null}),
            ),
            Dial(
              label: 'Moon size',
              value: num_(fx['moon_size'], 1),
              min: 0.2,
              max: 6,
              reset: 1,
              onChanged: (v) => set({'moon_size': v}, 'moon size'),
              onEnd: s.settle,
            ),
          ],
          const SizedBox(height: 8),
          _InfoPart(s, widget.m),
          // The same font, and otherwise no way to change it.
          if (info && !words) font,
          if (words || moon || info) const Quiet('Drag the boxes on the picture to move them, or their corner to resize.'),
        ]),
      ],
    );
  }
}

/// What else the picture can say about itself, in a block of its own.
class _InfoPart extends StatefulWidget {
  const _InfoPart(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_InfoPart> createState() => _InfoPartState();
}

/// A place as maps write it: `69.65, 18.96`, `33.45° S, 70.67° W` or `33°27'00"S 70°40'12"W`.
/// Null when it is none.
List<double>? placeOf(String text) {
  final t = text.toUpperCase().replaceAll(RegExp('[−–]'), '-').replaceAll(RegExp('[′’]'), "'").replaceAll(RegExp('[″”]'), '"');
  // Degrees, and minutes and seconds where they are written.
  const number = r'''(-?\d+(?:\.\d+)?)\s*°?\s*(?:(\d+(?:\.\d+)?)\s*'\s*)?(?:(\d+(?:\.\d+)?)\s*"\s*)?''';
  // The sides of the world stand either before each number or behind it.
  final before = RegExp(r'^[^\dA-Z-]*[NSEW](?![A-Z])').hasMatch(t);
  final all = RegExp(before ? r'(?<![A-Z])([NSEW])\s*' + number : '()$number(?:([NSEW])(?![A-Z]))?').allMatches(t).toList();
  if (all.length != 2) return null;
  final out = <(String, double)>[];
  for (final m in all) {
    final side = m.group(before ? 1 : 5) ?? '';
    final deg = double.parse(m.group(2)!).abs() + (double.tryParse(m.group(3) ?? '') ?? 0) / 60 + (double.tryParse(m.group(4) ?? '') ?? 0) / 3600;
    out.add((side, m.group(2)!.startsWith('-') || side == 'S' || side == 'W' ? -deg : deg));
  }
  // The latitude comes first, unless the letters say otherwise.
  if (out[0].$1 == 'E' || out[0].$1 == 'W') out.insert(0, out.removeLast());
  final (lat, long) = (out[0].$2, out[1].$2);
  return lat.abs() <= 90 && long.abs() <= 180 ? [lat, long] : null;
}

class _InfoPartState extends State<_InfoPart> {
  static const _kinds = {
    'camera': ('Camera settings', 'Shutter, ISO and aperture, where the photos say'),
    'photo': ('Photo number', null),
    'elapsed': ('Time passed', null),
    'speed': ('How much faster than life', null),
    'aurora': ('Sky brightness', 'A curve of what the app measured. It jumps with the aurora, but is not the Kp number'),
    'sun': ('Sun', 'Day, twilight or night, and the next sunset or sunrise'),
    'moon': ('Moon', 'How much is lit and how high it stands'),
    'progress': ('Progress line', null),
  };

  bool _wrong = false;

  List? get _spot => widget.m.fx['spot'] as List?;
  static String _words(List? v) => v == null ? '' : '${num_(v[0]).toStringAsFixed(3)}, ${num_(v[1]).toStringAsFixed(3)}';

  /// The same with the sides of the world, so a minus that got lost is seen.
  static String _sides(List v) {
    final (lat, long) = (num_(v[0]), num_(v[1]));
    return '${lat.abs().toStringAsFixed(3)}° ${lat < 0 ? 'S' : 'N'}, ${long.abs().toStringAsFixed(3)}° ${long < 0 ? 'W' : 'E'}';
  }

  void _place(String t) {
    final v = placeOf(t);
    setState(() => _wrong = t.trim().isNotEmpty && v == null);
    if (v == null && t.trim().isNotEmpty) return;
    final fx = widget.m.fx;
    final first = widget.m.raw['set']?['first_ms'] as int?;
    widget.s.edit({
      'fx': {
        'spot': v,
        // The camera most likely keeps the same time as this computer did that day.
        if (fx['spot'] == null && v != null && first != null) 'spot_zone': DateTime.fromMillisecondsSinceEpoch(first).timeZoneOffset.inMinutes / 60,
      },
    }, label: 'spot');
  }

  @override
  Widget build(BuildContext context) {
    final (s, fx) = (widget.s, widget.m.fx);
    final on = [for (final k in (fx['info'] as List?) ?? const []) k as String];
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    final sky = on.contains('sun') || on.contains('moon');
    String zone(double h) => 'UTC${h < 0 ? '−' : '+'}${h.abs().truncate()}${h % 1 == 0 ? '' : ':${((h.abs() % 1) * 60).round().toString().padLeft(2, '0')}'}';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Text('Information', style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
        for (final e in _kinds.entries)
          Toggle(
            e.value.$1,
            on.contains(e.key),
            // Always in the same order, whichever was switched on first.
            (v) => set({
              'info': [
                for (final k in _kinds.keys)
                  if (k == e.key ? v : on.contains(k)) k,
              ],
            }),
            note: e.value.$2,
          ),
        if (sky) ...[
          const SizedBox(height: 6),
          ProjectField(
            s,
            _words(_spot),
            _place,
            same: (t) => _words(placeOf(t)) == _words(_spot),
            decoration: InputDecoration(
              labelText: 'Where it was taken',
              hintText: '69.650, 18.960',
              helperText: _spot == null ? 'As you copy it from a map. Stays in this project.' : _sides(_spot!),
              helperMaxLines: 2,
              errorText: _wrong ? 'Two numbers, such as 69.650, 18.960' : null,
              isDense: true,
              border: const OutlineInputBorder(),
            ),
          ),
          Dial(
            label: 'The camera\'s clock',
            value: num_(fx['spot_zone']),
            min: -12,
            max: 14,
            divisions: 104,
            reset: 0,
            unit: const Unit(' h', digits: 2),
            show: zone,
            onChanged: (v) => set({'spot_zone': v}, 'zone'),
            onEnd: s.settle,
          ),
        ],
        if (on.isNotEmpty) ...[
          Dial(
            label: 'Size',
            value: num_(fx['info_size'], 1),
            min: 0.4,
            max: 4,
            reset: 1,
            onChanged: (v) => set({'info_size': v}, 'info size'),
            onEnd: s.settle,
          ),
          const SizedBox(height: 4),
          Choice<String>(spots, fx['info_xy'] != null ? '' : (fx['info_at'] as String?) ?? 'top_left', (v) => set({'info_at': v, 'info_xy': null})),
        ],
      ],
    );
  }
}

/// The spots the clock and moon snap to.
const spots = {
  'top_left': 'Top left',
  'top_middle': 'Top middle',
  'top_right': 'Top right',
  'bottom_left': 'Bottom left',
  'bottom_middle': 'Bottom middle',
  'bottom_right': 'Bottom right',
};

const builtInFont = 'Barlow Condensed (built in)';

/// The fonts of this computer. Reading their names takes a moment, so they are read once.
Future<List<Json>>? _fonts;
Future<List<Json>> fontsOf(Session s) => _fonts ??= s.engine.callSlow('fonts').then<List<Json>>((l) => [for (final f in l as List? ?? const []) (f as Map).cast<String, dynamic>()]).catchError((Object _) {
  _fonts = null;
  return <Json>[];
});

/// Something that is set in a window: its name, what it is now, and the buttons.
class _Fact extends StatelessWidget {
  const _Fact(this.name, this.value, this.buttons);
  final String name, value;
  final List<Widget> buttons;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(name, style: quiet),
              Text(value, style: const TextStyle(fontSize: 13)),
            ],
          ),
        ),
        const SizedBox(width: 8),
        ...buttons,
      ],
    ),
  );
}

/// The font of the clock and the place, and a way to another.
class _FontRow extends StatelessWidget {
  const _FontRow(this.s, this.path);
  final Session s;
  final String path;

  @override
  Widget build(BuildContext context) => FutureBuilder(
    future: path.isEmpty ? null : fontsOf(s),
    builder: (context, all) {
      final known = all.data?.where((f) => f['path'] == path).firstOrNull?['name'];
      return _Fact('Font', path.isEmpty ? builtInFont : '${known ?? path.split(RegExp(r'[\\/]')).last.split('.').first}', [SmallButton('Change', () => _pick(context))]);
    },
  );

  Future<void> _pick(BuildContext context) async {
    var filter = '';
    final picked = await showDialog<String>(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setDialog) => AlertDialog(
          title: const Text('Font'),
          content: SizedBox(
            width: 360,
            height: 420,
            child: Column(
              children: [
                TextField(
                  autofocus: true,
                  decoration: const InputDecoration(hintText: 'Search', isDense: true, prefixIcon: Icon(Icons.search, size: 18)),
                  onChanged: (v) => setDialog(() => filter = v.toLowerCase()),
                ),
                const SizedBox(height: 8),
                Expanded(
                  child: FutureBuilder(
                    future: fontsOf(s),
                    builder: (context, all) {
                      final shown = [
                        for (final f in [
                          {'name': builtInFont, 'path': ''},
                          ...?all.data,
                        ])
                          if ('${f['name']}'.toLowerCase().contains(filter)) f,
                      ];
                      return Column(
                        children: [
                          if (!all.hasData) const LinearProgressIndicator(minHeight: 2),
                          Expanded(
                            child: ListView.builder(
                              itemCount: shown.length,
                              itemBuilder: (context, i) => ListTile(dense: true, title: Text('${shown[i]['name']}'), onTap: () => Navigator.pop(context, '${shown[i]['path']}')),
                            ),
                          ),
                        ],
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
          actions: [TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel'))],
        ),
      ),
    );
    if (picked != null) {
      s.edit({
        'fx': {'clock_font': picked},
      });
    }
  }
}

/// How the clock is written, and how it runs.
class _Clock extends StatefulWidget {
  const _Clock(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_Clock> createState() => _ClockState();
}

class _ClockState extends State<_Clock> {
  /// The format was emptied by hand, and is about to be written anew.
  bool _emptied = false;

  static const _month = {'jan': 1, 'feb': 2, 'mar': 3, 'apr': 4, 'may': 5, 'jun': 6, 'jul': 7, 'aug': 8, 'sep': 9, 'oct': 10, 'nov': 11, 'dec': 12};

  /// `2 April 2026, 22:31`, or `2026-04-02 22:31`.
  static DateTime? timeOf(String text) {
    final t = text.trim();
    if (RegExp(r'^(\d{1,2})\.?\s+([A-Za-z]{3})[a-z]*\.?\s+(\d{4}),?\s+(\d{1,2})[:.](\d{2})$').firstMatch(t) case final m?) {
      final (d, mo, y, h, mi) = (int.parse(m[1]!), _month[m[2]!.toLowerCase()], int.parse(m[3]!), int.parse(m[4]!), int.parse(m[5]!));
      if (mo == null || h > 23 || mi > 59) return null;
      final at = DateTime.utc(y, mo, d, h, mi);
      // 31 June would become 1 July.
      return at.day == d ? at : null;
    }
    return RegExp(r'^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}$').hasMatch(t) ? DateTime.tryParse('${t}Z') : null;
  }

  /// Asks when the first photo really was taken, and moves the clock by the difference.
  Future<void> _setTime(DateTime camera, DateTime now) async {
    final t = await askText(context, 'When was the first photo taken?', dateText(now), button: 'Set', fits: (t) => timeOf(t) != null);
    final real = t == null ? null : timeOf(t);
    if (real != null) {
      widget.s.edit({
        'fx': {'clock_shift': real.difference(camera).inMinutes},
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final (s, fx) = (widget.s, widget.m.fx);
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    final format = '${fx['clock_format'] ?? ''}';
    if (format.trim().isNotEmpty) _emptied = false;
    final written = _emptied || format.trim().isNotEmpty;
    final shift = num_(fx['clock_shift']).round();
    final first = DateTime.fromMillisecondsSinceEpoch(widget.m.set['first_ms'] as int, isUtc: true);
    // Whole minutes, as they are shown and typed.
    final camera = DateTime.utc(first.year, first.month, first.day, first.hour, first.minute);
    final now = camera.add(Duration(minutes: shift));
    String hm(int m) => m == 0 ? 'None' : '${m < 0 ? '−' : '+'}${m.abs() < 60 ? '' : '${m.abs() ~/ 60} h '}${m.abs() % 60} min';
    return Padding(
      padding: const EdgeInsets.only(left: 8, bottom: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // A written format says all of this itself.
          if (!written) ...[
            Choice<String>(
              const {'minutes': 'Minutes', 'seconds': 'Seconds', 'millis': 'Milliseconds'},
              (fx['clock_detail'] as String?) ?? 'minutes',
              (v) => set({'clock_detail': v}),
            ),
            const SizedBox(height: 6),
            Choice<bool>(const {false: '24 hours', true: '12 hours'}, fx['clock_12h'] == true, (v) => set({'clock_12h': v})),
            Toggle('Date below', fx['clock_date'] != false, (v) => set({'clock_date': v})),
          ],
          Toggle('Write the format', written, (v) {
            setState(() => _emptied = false);
            set({'clock_format': v ? autoFormat(fx) : ''});
          }),
          if (written) ...[
            ProjectField(
              s,
              format,
              (v) {
                setState(() => _emptied = v.trim().isEmpty);
                set({'clock_format': v}, 'clock format');
              },
              lines: 4,
              style: const TextStyle(fontSize: 13, fontFamily: 'monospace'),
              decoration: const InputDecoration(isDense: true, border: OutlineInputBorder(), helperText: 'One line per row. The first row is the big one.'),
            ),
            const Quiet(
              'HH hour (00-23), h hour (1-12), mm minutes, ss seconds, SSS milliseconds, a am/pm, d day, MMMM month, MMM short month, MM month number, yyyy year, EEEE weekday, EEE short weekday. Words go in single quotes.',
            ),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final (name, f) in const [
                  ('Big time, date below', 'HH:mm\nd MMMM yyyy'),
                  ('Weekday too', 'HH:mm\nEEEE d MMMM'),
                  ('Seconds', 'HH:mm:ss\nd MMM yyyy'),
                  ('Stopwatch', 'HH:mm:ss.SSS'),
                ])
                  SmallButton(name, () => set({'clock_format': f})),
              ],
            ),
          ],
          Toggle(
            'Run smoothly between photos',
            fx['clock_smooth'] != false,
            (v) => set({'clock_smooth': v}),
            note: fx['clock_smooth'] != false ? 'Counts on between photos, as if filmed' : 'Shows each photo\'s own time',
          ),
          // Months and years are set below, not dragged.
          if (shift.abs() <= 720)
            Dial(
              label: 'Correct the camera clock',
              value: shift.toDouble(),
              min: -720,
              max: 720,
              divisions: 96,
              reset: 0,
              unit: const Unit(' min'),
              show: (v) => hm(v.round()),
              onChanged: (v) => set({'clock_shift': v.round()}, 'clock shift'),
              onEnd: s.settle,
            ),
          _Fact('First photo', dateText(now), [
            if (shift.abs() > 720) ListIcon(Icons.restart_alt, 'Back to the camera\'s time', () => set({'clock_shift': 0})),
            SmallButton('Set the time', () => _setTime(camera, now)),
          ]),
        ],
      ),
    );
  }
}

/// The format the engine builds from the simple choices.
String autoFormat(Json fx) {
  final h12 = fx['clock_12h'] == true;
  var t = h12 ? 'h:mm' : 'HH:mm';
  t += switch (fx['clock_detail']) {
    'seconds' => ':ss',
    'millis' => ':ss.SSS',
    _ => '',
  };
  if (h12) t += ' a';
  if (fx['clock_date'] != false) t += '\nd MMMM yyyy';
  return t;
}

/// Hides the tripod or car under the camera.
class _Mount extends StatelessWidget {
  const _Mount(this.s, this.fx);
  final Session s;
  final Json fx;

  @override
  Widget build(BuildContext context) {
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    final corners = ((fx['mount_outline'] as List?) ?? const []).length;
    final drawn = corners >= 3;
    final on = num_(fx['patch_below']) > 0 || drawn;
    final car = fx['mount'] == 'car';
    return Part('Hide the mount', [
      // An outline says itself what is hidden.
      if (!drawn)
        Choice<String>(
          const {'off': 'Off', 'tripod': 'Tripod', 'car': 'Car'},
          on ? (fx['mount'] as String?) ?? 'tripod' : 'off',
          (v) => set(v == 'off' ? {'patch_below': 0} : {'mount': v, if (!on) 'patch_below': v == 'car' ? 35 : 14}),
        ),
      Quiet(drawn ? 'Your outline, $corners corners. It sets the size and shape.' : 'Or draw its outline on the picture, corner by corner.'),
      const SizedBox(height: 4),
      Wrap(
        spacing: 6,
        runSpacing: 6,
        children: [
          SmallButton(drawn ? 'Change the outline' : 'Draw the outline', () => s.startOutline(), icon: Icons.draw_outlined),
          if (corners > 0) SmallButton('Remove the outline', () => set({'mount_outline': <Object>[]})),
        ],
      ),
      const SizedBox(height: 6),
      if (on && !drawn)
        Dial(
          label: 'Size',
          value: num_(fx['patch_below']),
          min: 1,
          max: 60,
          reset: car ? 35 : 14,
          unit: Unit.degrees,
          show: (v) => '${v.round()}° around straight down',
          onChanged: (v) => set({'patch_below': v}, 'patch'),
          onEnd: s.settle,
        ),
      if (on && car && !drawn) ...[
        Dial(
          label: 'Length',
          value: num_(fx['mount_length'], 2.2),
          min: 1,
          max: 5,
          reset: 2.2,
          unit: const Unit(' times as long as wide', digits: 1),
          onChanged: (v) => set({'mount_length': v}, 'mount length'),
          onEnd: s.settle,
        ),
        Dial(
          label: 'Direction',
          value: num_(fx['mount_turn']),
          min: -180,
          max: 180,
          reset: 0,
          unit: Unit.degrees,
          onChanged: (v) => set({'mount_turn': v}, 'mount turn'),
          onEnd: s.settle,
        ),
      ],
      if (on && !drawn) ...[
        for (final (k, name) in const [(0, 'Move it forward or back'), (1, 'Move it sideways')])
          Dial(
            label: name,
            value: num_(((fx['mount_shift'] as List?) ?? const [0, 0])[k]),
            min: -40,
            max: 40,
            reset: 0,
            unit: Unit.degrees,
            show: (v) => v.abs() < 0.5 ? 'Straight down' : '${v.round()}°',
            onChanged: (v) {
              final sh = [
                for (final x in (fx['mount_shift'] as List?) ?? const [0, 0]) num_(x),
              ];
              sh[k] = v;
              set({'mount_shift': sh}, 'mount shift');
            },
            onEnd: s.settle,
          ),
      ],
      if (on) ...[
        const SizedBox(height: 6),
        const Text('Fill with', style: TextStyle(fontSize: 13)),
        const SizedBox(height: 4),
        Choice<String>(
          const {'ground': 'Ground around it', 'blur': 'Soft', 'dark': 'Black', 'blur_dark': 'Soft black', 'smart': 'Smart fill', 'patch': 'Your own'},
          (fx['mount_fill'] as String?) ?? 'ground',
          (v) => set({'mount_fill': v}),
        ),
        Quiet(switch (fx['mount_fill']) {
          'blur' => 'Filled smoothly from the colours around it, with nothing mirrored.',
          'dark' => 'A clean black shape.',
          'blur_dark' => 'A dark, soft shape that fades into the ground.',
          'smart' => 'Rebuilt from the texture of the ground around it, once for the whole video. Takes a few seconds.',
          'patch' => 'A picture of yours, or a plain colour, laid flat under the camera and turned with the mount.',
          _ => 'The ground around it, folded in at the edge and soft in the middle. Most natural on even ground.',
        }),
        if (fx['mount_fill'] == 'patch') _OwnPatch(s, fx),
      ],
    ]);
  }
}

/// A picture and a colour for the patch over the mount.
class _OwnPatch extends StatelessWidget {
  const _OwnPatch(this.s, this.fx);
  final Session s;
  final Json fx;

  static const colours = {
    'black': [0.02, 0.02, 0.02],
    'grey': [0.12, 0.12, 0.12],
    'white': [0.92, 0.92, 0.92],
    'amber': [0.95, 0.68, 0.29],
  };

  @override
  Widget build(BuildContext context) {
    void set(Json v) => s.edit({'fx': v});
    final picture = (fx['mount_picture'] as String?) ?? '';
    final c = [
      for (final v in (fx['mount_colour'] as List?) ?? const [0.12, 0.12, 0.12]) num_(v).toDouble(),
    ];
    double far(List<double> a) => [for (var i = 0; i < 3; i++) (a[i] - c[i]).abs()].reduce(math.max);
    final colour = colours.entries.firstWhere((e) => far(e.value) < 0.02, orElse: () => const MapEntry('', [])).key;
    final own = picture.split(RegExp(r'[\\/]'));
    // Written there by the button below.
    final logo = own.last == 'logo.png' && picture == '${s.model?.raw['cache']}${Platform.pathSeparator}logo.png';
    final name = picture.isEmpty ? 'No picture, just the colour.' : (logo ? 'The app logo.' : own.last);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const SizedBox(height: 6),
        Quiet(name),
        const SizedBox(height: 4),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            SmallButton('Picture', () async {
              final f = await pickFile('Pictures', const ['png', 'jpg', 'jpeg'], const ['image/png', 'image/jpeg']);
              if (f != null) set({'mount_picture': f});
            }, icon: Icons.image_outlined),
            SmallButton('App logo', () async {
              final folder = (s.model?.raw['cache'] as String?) ?? Directory.systemTemp.path;
              await Directory(folder).create(recursive: true);
              set({'mount_picture': await writeLogo(folder)});
            }),
            if (picture.isNotEmpty) SmallButton('No picture', () => set({'mount_picture': ''})),
          ],
        ),
        const SizedBox(height: 8),
        const Text('Colour', style: TextStyle(fontSize: 13)),
        const SizedBox(height: 4),
        Choice<String>(const {'black': 'Black', 'grey': 'Grey', 'white': 'White', 'amber': 'Amber'}, colour, (v) => set({'mount_colour': colours[v]})),
      ],
    );
  }
}

class _Compare extends StatefulWidget {
  const _Compare(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_Compare> createState() => _CompareState();
}

class _CompareState extends State<_Compare> {
  String? _file, _kind;
  double _dir = -1;
  bool _busy = false;

  /// The first photo of the section the picture is of, and one past its last.
  (int, int)? _of;
  (int, int) get _section => (widget.m.from, widget.m.to);

  @override
  void didUpdateWidget(_Compare old) {
    super.didUpdateWidget(old);
    // A picture of other photos would lead to the wrong ones.
    if (_of != _section && !_busy) _file = _kind = _of = null;
  }

  Session get s => widget.s;

  /// A direction asked for while a picture was being made, done next.
  double? _next;
  bool _turning = false;

  Future<void> _picture(String kind) async {
    setState(() {
      _busy = true;
      _kind = kind;
      _of = _section;
    });
    final at = kind == 'slice' ? s.status.value.yaw : _dir;
    try {
      final r = await s.engine.callSlow('picture', {'kind': kind, 'at': at}) as Json;
      if (mounted) setState(() => _file = r['file'] as String);
    } on EngineError catch (e) {
      s.notice.value = e.message;
    }
    if (mounted) {
      setState(() {
        _busy = false;
        if (_of != _section) _file = _kind = _of = null;
      });
    }
  }

  /// Follows the Direction slider while it moves: the sky is already in memory.
  Future<void> _turn(double dir) async {
    _next = dir;
    if (_turning) return;
    _turning = true;
    while (_next != null && mounted) {
      final at = _next!;
      _next = null;
      try {
        final r = await s.engine.callSlow('picture', {'kind': 'sky', 'at': at}) as Json;
        if (mounted) setState(() => _file = r['file'] as String);
      } on EngineError catch (e) {
        s.notice.value = e.message;
        break;
      }
    }
    _turning = false;
  }

  @override
  Widget build(BuildContext context) {
    final how = s.compare;
    final mode = how['mode'] as String;
    // Where the playhead is now, which may have moved since this was drawn.
    int other() => how['with'] as int? ?? s.status.value.photo.round();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Compare', [
          Choice<String>(const {'off': 'Off', 'split': 'Two photos', 'difference': 'Difference', 'before': 'Before and after'}, mode, (v) {
            // Tall videos split above and below unless chosen otherwise.
            final down = how['down'] as bool? ?? num_(widget.m.view['aspect'], 1) < 1;
            s.setCompare(switch (v) {
              'split' => {'mode': v, 'with': other(), 'at': 0.5, 'down': down},
              'difference' => {'mode': v, 'with': other(), 'boost': 4},
              'before' => {'mode': v, 'at': 0.5, 'down': down},
              _ => {'mode': 'off'},
            });
          }),
          Quiet(switch (mode) {
            'split' => 'Photo ${other() + 1}, the B flag on the timeline, on the other side. Drag the divider.',
            'difference' => 'Black means the same as photo ${other() + 1}, the B flag on the timeline.',
            'before' => 'The untouched photo is ${how['down'] == true ? 'at the bottom' : 'on the right'}.',
            _ => 'The picture next to another photo, or next to the untouched one. Holding the picture shows the untouched photo too.',
          }),
          if (mode == 'split' || mode == 'before') ...[
            const SizedBox(height: 10),
            Text('Layout', style: TextStyle(fontSize: 12.5, color: Tone.fog)),
            const SizedBox(height: 4),
            Choice<bool>(const {false: 'Side by side', true: 'Above and below'}, how['down'] == true, (v) => s.setCompare({...how, 'down': v})),
          ],
          if (mode == 'before') ...[
            const SizedBox(height: 6),
            Text(changes(widget.m).isEmpty ? 'Nothing changed yet, so both sides look the same.' : 'After has', style: const TextStyle(fontSize: 13)),
            const SizedBox(height: 4),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final c in changes(widget.m))
                  Chip(
                    label: Text(c, style: const TextStyle(fontSize: 12)),
                    visualDensity: VisualDensity.compact,
                  ),
              ],
            ),
          ],
          if (mode == 'split' || mode == 'difference') SmallButton('Use the photo here', () => s.setCompare({...how, 'with': s.status.value.photo.round()})),
          if (mode == 'difference')
            Dial(label: 'Make differences stronger', value: num_(how['boost']), min: 1, max: 16, reset: 4, unit: const Unit('x', digits: 1), onChanged: (v) => s.setCompare({...how, 'boost': v})),
        ]),
        const Divider(),
        Part('The whole night at once', [
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [SmallButton('Whole sky over time', _busy ? null : () => _picture('sky')), SmallButton('This view over time', _busy ? null : () => _picture('slice'))],
          ),
          if (_file == null && !_busy) const Quiet('The whole night in one picture, left to right.'),
          if (_busy) const Padding(padding: EdgeInsets.symmetric(vertical: 10), child: LinearProgressIndicator(minHeight: 2)),
          if (_file != null && !_busy) ...[
            const SizedBox(height: 8),
            _PictureStrip(s, _file!),
            Quiet(
              _kind == 'sky'
                  ? '${widget.m.is360 ? 'Straight up at the top.' : 'The top of the photos at the top.'} ${onPhone ? 'Tap' : 'Click'} to go there.'
                  : 'Where the preview looks. ${onPhone ? 'Tap' : 'Click'} to go there.',
            ),
          ],
          if (_kind == 'sky' && widget.m.is360)
            Dial(
              label: 'Direction',
              value: _dir,
              min: -1,
              max: 360,
              reset: -1,
              unit: Unit.degrees,
              show: (v) => v < 0 ? 'All around' : '${v.round()}°',
              onChanged: (v) {
                setState(() => _dir = v < 0 ? -1 : v);
                _turn(_dir);
              },
            ),
        ]),
        if (s.frames case final f?) ...[
          const Divider(),
          Part('Measured in every photo', [
            const Quiet('Where these jump, the video jumps too.'),
            Graph([(f.sky, Tone.aurora, 'Sky'), (f.ground, Tone.fog, 'Ground'), (f.luma, Tone.snow, 'Whole photo')], s: s, title: 'Brightness'),
            Graph([(f.yaw, Tone.twilight, 'Sideways'), (f.pitch, Tone.aurora, 'Up and down'), (f.roll, Tone.lamp, 'Rotation')], s: s, title: 'Movement in degrees'),
            Graph([(f.match, Tone.twilight, 'Match')], s: s, title: 'How well photos line up'),
            Graph([(f.sharp, Tone.lamp, 'Sharpness')], s: s, title: 'Sharpness'),
          ]),
        ],
      ],
    );
  }
}

/// What the result has that the untouched photo has not.
List<String> changes(Model m) {
  final fx = m.fx;
  final look = m.look;
  return [
    if (m.align['on'] == true) 'Steadied',
    if (m.light['preset'] case final p? when p != 'none' && p != 'off') 'Light: ${_Light.presets[p]?.$1 ?? p}',
    if (['exposure', 'contrast', 'saturation', 'warmth', 'tint', 'shadows'].any((k) => num_(look[k]).abs() > 0.005)) 'Colours',
    if (look['lut'] != null && num_(look['lut_amount']) > 0) 'Colour table',
    if (num_(m.view['level_pitch']).abs() + num_(m.view['level_roll']).abs() > 0.05) 'Horizon levelled',
    if (num_(fx['star_trails']) > 0) 'Star trails',
    if (num_(fx['denoise']) > 0) 'Less noise',
    if (fx['remove_passing'] == true) 'Passers-by removed',
    if (num_(fx['patch_below']) > 0 || ((fx['mount_outline'] as List?) ?? const []).length > 2) 'Mount hidden',
    if (fx['clock'] == true || fx['moon'] == true || '${fx['place'] ?? ''}'.trim().isNotEmpty || (fx['info'] as List?)?.isNotEmpty == true) 'Clock and text',
  ];
}

/// An analysis picture over the section. Click or drag to move the playhead.
class _PictureStrip extends StatelessWidget {
  const _PictureStrip(this.s, this.file);
  final Session s;
  final String file;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, c) {
      final m = s.model!;
      void go(Offset p) => s.seekPhoto(m.from + (p.dx / c.maxWidth).clamp(0.0, 1.0) * (m.to - 1 - m.from));
      return GestureDetector(
        onTapDown: (d) => go(d.localPosition),
        onHorizontalDragUpdate: (d) => go(d.localPosition),
        onDoubleTap: () => showDialog<void>(
          context: context,
          builder: (_) => Dialog(
            insetPadding: const EdgeInsets.all(24),
            child: InteractiveViewer(maxScale: 8, child: Image.file(File(file))),
          ),
        ),
        child: Stack(
          children: [
            Image.file(File(file), width: c.maxWidth, height: 120, fit: BoxFit.fill, gaplessPlayback: true),
            ValueListenableBuilder(
              valueListenable: s.status,
              builder: (_, st, _) => Positioned(
                left: ((st.photo - m.from) / math.max(1, m.to - 1 - m.from)).clamp(0.0, 1.0) * (c.maxWidth - 1.5),
                top: 0,
                bottom: 0,
                child: Container(width: 1.5, color: Tone.lamp),
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// Lines over all photos, with the values at the playhead. Click to go there.
class Graph extends StatelessWidget {
  const Graph(this.lines, {super.key, required this.s, this.title});
  final List<(List<double>, Color, String)> lines;
  final Session s;
  final String? title;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, c) {
      void go(Offset p) => s.seekPhoto((p.dx / c.maxWidth).clamp(0, 1) * (s.model!.count - 1));
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (title != null)
            Padding(
              padding: const EdgeInsets.only(top: 8, bottom: 4),
              child: Text(title!, style: const TextStyle(fontSize: 12.5)),
            ),
          GestureDetector(
            onTapDown: (d) => go(d.localPosition),
            onHorizontalDragUpdate: (d) => go(d.localPosition),
            child: SizedBox(
              height: 74,
              width: c.maxWidth,
              child: CustomPaint(painter: _GraphPainter(lines, s)),
            ),
          ),
          ValueListenableBuilder(
            valueListenable: s.status,
            builder: (_, st, _) {
              final i = st.photo.round();
              return Wrap(
                spacing: 12,
                children: [
                  for (final (d, color, name) in lines)
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(width: 8, height: 3, color: color),
                        const SizedBox(width: 5),
                        Text('$name ${i >= 0 && i < d.length ? d[i].toStringAsFixed(2) : ''}', style: quiet.copyWith(fontSize: 11).merge(digits)),
                      ],
                    ),
                ],
              );
            },
          ),
        ],
      );
    },
  );
}

class _GraphPainter extends CustomPainter {
  _GraphPainter(this.lines, this.s) : super(repaint: s.status);
  final List<(List<double>, Color, String)> lines;
  final Session s;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = Tone.dusk);
    final n = s.model?.count ?? 0;
    if (n < 2) return;
    var (lo, hi) = (double.infinity, -double.infinity);
    for (final (d, _, _) in lines) {
      for (final v in d) {
        lo = math.min(lo, v);
        hi = math.max(hi, v);
      }
    }
    if (hi - lo < 1e-3) (lo, hi) = (lo - 0.5, hi + 0.5);
    for (final (d, c, _) in lines) {
      final path = Path();
      final step = math.max(1, n ~/ math.max(1, size.width * 2));
      for (var i = 0; i < d.length; i += step) {
        final p = Offset(size.width * i / (n - 1), 3 + (size.height - 6) * (1 - (d[i] - lo) / (hi - lo)));
        i == 0 ? path.moveTo(p.dx, p.dy) : path.lineTo(p.dx, p.dy);
      }
      canvas.drawPath(
        path,
        Paint()
          ..color = c
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2,
      );
    }
    final x = size.width * s.status.value.photo / (n - 1);
    canvas.drawLine(Offset(x, 0), Offset(x, size.height), Paint()..color = Tone.lamp);
  }

  @override
  bool shouldRepaint(_GraphPainter o) => o.lines.first.$1 != lines.first.$1;
}

/// Opens every photo in a grid beside the picture. A button as wide as its words.
class _ManagerTile extends StatelessWidget {
  const _ManagerTile(this.s);
  final Session s;

  @override
  Widget build(BuildContext context) {
    final open = s.managerOpen;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 0),
      child: Align(
        alignment: Alignment.centerLeft,
        child: Tooltip(
          message: open ? 'Close the photo manager' : 'Every photo, pick which to use',
          child: Material(
            color: open ? Tone.ridge : Colors.transparent,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(6),
              side: BorderSide(color: Tone.ridge),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: () => s.showManager(!open),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(10, 7, 8, 7),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(open ? Icons.grid_view_rounded : Icons.grid_view, size: 17, color: Tone.lamp),
                    const SizedBox(width: 8),
                    const Text('Photo manager', style: TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
                    if (!onPhone) ...[const SizedBox(width: 10), const _Key('M')],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A key on the keyboard, drawn small.
class _Key extends StatelessWidget {
  const _Key(this.k);
  final String k;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
    decoration: BoxDecoration(
      border: Border.all(color: Tone.ridge),
      borderRadius: BorderRadius.circular(4),
    ),
    child: Text(k, style: TextStyle(fontSize: 11, color: Tone.fog)),
  );
}

/// What a light mode does, step by step, with every value open to change. Changing one makes it Custom.
class _LightInside extends StatelessWidget {
  const _LightInside(this.s, this.f, this.round);
  final Session s;
  final Frames f;

  /// The photos see all around. Flat ones are measured from their top to their bottom instead.
  final bool round;

  void _set(String k, Object v, {bool end = false}) {
    final r = {...f.lightRecipe, k: v};
    s.edit({
      'light': {'preset': 'custom', 'custom': r},
    }, label: 'light recipe');
    if (end) s.settle();
  }

  static String _deg(double d) => d.round() == 0 ? 'the horizon' : (d < 0 ? '${-d.round()}° down' : '${d.round()}° up');

  /// The band is kept in degrees above the horizon. A flat photo's rows are spread over all 180.
  static double _down(double deg) => (90 - deg) / 1.8;
  static double _up(double part) => 90 - part * 1.8;

  /// Whether a recipe differs from the one every project begins with.
  static bool made(Object? recipe) {
    if (recipe is! Map) return false;
    const plain = {'from': -60, 'to': -2, 'window': 4, 'follow': 12, 'limit': 2.5};
    return plain.entries.any((e) => (num_(recipe[e.key], e.value.toDouble()) - e.value).abs() > 1e-3) || (recipe['trend'] ?? 'none') != 'none' || recipe['colour'] == false;
  }

  @override
  Widget build(BuildContext context) {
    final r = f.lightRecipe;
    final from = num_(r['from'], -60), to = num_(r['to'], -2);
    final trend = '${r['trend'] ?? 'none'}';
    // On a flat photo from the top, so the slider's left end is the upper edge.
    final (a, b) = round ? (from, to) : (_down(to).clamp(0.0, 100.0), _down(from).clamp(0.0, 100.0));
    String at(double v) => round ? _deg(v) : '${v.round()}%';
    Widget head(String text) => Padding(
      padding: const EdgeInsets.only(top: 10, bottom: 2),
      child: Text(text, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        head('Measured band'),
        _Band(from, to, round ? null : s.model!.photoAspect),
        RangeSlider(
          values: RangeValues(a, b),
          min: round ? -90 : 0,
          max: round ? 90 : 100,
          divisions: round ? 180 : 100,
          labels: RangeLabels(at(a), at(b)),
          onChanged: (v) => s.edit({
            'light': {
              'preset': 'custom',
              'custom': {...r, 'from': round ? v.start : _up(v.end), 'to': round ? v.end : _up(v.start)},
            },
          }, label: 'light recipe'),
          onChangeEnd: (_) => s.settle(),
        ),
        Quiet('From ${at(a)} to ${at(b)}${round ? '' : ' of the way down'}.'),
        head('Flicker'),
        Dial(
          label: 'Neighbours on each side',
          value: num_(r['window'], 4),
          min: 1,
          max: 30,
          divisions: 29,
          reset: 4,
          unit: Unit.photos,
          onChanged: (v) => _set('window', v.round()),
          onEnd: s.settle,
        ),
        Graph([(f.lightFlicker, Tone.aurora, 'Flicker factor')], s: s),
        head('Trend'),
        Choice<String>(const {'none': 'Keep it', 'follow': 'Follow smoothly', 'level': 'One level'}, trend, (v) => _set('trend', v, end: true)),
        if (trend == 'follow')
          Dial(
            label: 'Follows about',
            value: num_(r['follow'], 12),
            min: 2,
            max: 200,
            reset: 12,
            unit: Unit.photos,
            onChanged: (v) => _set('follow', v),
            onEnd: s.settle,
          ),
        if (trend != 'none') Graph([(f.lightTrend, Tone.lamp, 'Trend factor')], s: s),
        head('Limit'),
        Dial(
          label: 'Largest change',
          value: num_(r['limit'], 2.5),
          min: 1.05,
          max: 8,
          reset: 2.5,
          unit: const Unit('x', digits: 2),
          onChanged: (v) => _set('limit', v),
          onEnd: s.settle,
        ),
        Toggle('Each colour on its own', r['colour'] != false, (v) => _set('colour', v, end: true), note: 'Also evens out shifts of colour'),
      ],
    );
  }
}

/// The measured band, drawn on a side view of the camera's sphere, or on a flat photo.
class _Band extends StatelessWidget {
  const _Band(this.from, this.to, this.flat);
  final double from, to;

  /// Width over height of flat photos. Null when they see all around.
  final double? flat;

  @override
  Widget build(BuildContext context) => SizedBox(
    height: 70,
    child: CustomPaint(painter: _BandPaint(from, to, flat), size: Size.infinite),
  );
}

class _BandPaint extends CustomPainter {
  _BandPaint(this.from, this.to, this.flat);
  final double from, to;
  final double? flat;

  @override
  void paint(Canvas canvas, Size size) {
    final line = Paint()
      ..style = PaintingStyle.stroke
      ..color = Tone.fog;
    final fill = Paint()..color = Tone.lamp.withValues(alpha: 0.35);
    var left = size.height;
    if (flat case final aspect?) {
      final h = size.height - 12;
      final photo = Rect.fromLTWH(4, 6, math.min(h * aspect, size.width * 0.5), h);
      double y(double deg) => photo.top + h * (90 - deg).clamp(0, 180) / 180;
      canvas.drawRect(Rect.fromLTRB(photo.left, y(to), photo.right, y(from)), fill);
      canvas.drawRect(photo, line);
      left = photo.right;
    } else {
      final c = Offset(size.height / 2 + 4, size.height / 2);
      final r = size.height / 2 - 4;
      canvas.drawCircle(c, r, line);
      canvas.drawLine(c - Offset(r + 4, 0), c + Offset(r + 4, 0), line..color = Tone.ridge);
      // Angles from the horizon, drawn on the right half of the circle.
      final a0 = -to * math.pi / 180, a1 = -from * math.pi / 180;
      canvas.drawArc(Rect.fromCircle(center: c, radius: r), a0, a1 - a0, true, fill);
      canvas.drawArc(
        Rect.fromCircle(center: c, radius: r),
        a0,
        a1 - a0,
        false,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3
          ..color = Tone.lamp,
      );
    }
    final tp = TextPainter(
      text: TextSpan(
        text: 'Only the amber part is measured, so the sky or a car can be left out.',
        style: TextStyle(fontSize: 11.5, color: Tone.fog),
      ),
      textDirection: TextDirection.ltr,
    )..layout(maxWidth: math.max(40, size.width - left - 16));
    tp.paint(canvas, Offset(left + 12, (size.height - tp.height) / 2));
  }

  @override
  bool shouldRepaint(_BandPaint o) => o.from != from || o.to != to || o.flat != flat;
}
