/// The side panels. Each one edits a part of the project.
library;

import 'dart:io';
import 'dart:math' as math;

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

enum PanelKind {
  photos('Photos', Icons.photo_library_outlined),
  steady('Steady', Icons.anchor),
  light('Light', Icons.wb_twilight),
  move('Camera', Icons.videocam_outlined),
  speed('Speed', Icons.speed),
  look('Look', Icons.palette_outlined),
  effects('Effects', Icons.auto_awesome_outlined),
  compare('Compare', Icons.compare);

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
        children: switch (kind) {
          PanelKind.photos => [_Review(s, m), _Section(s, m), _Gaps(s, m)],
          PanelKind.steady => [_Steady(s, m)],
          PanelKind.light => [_Light(s, m)],
          PanelKind.move => [_Takes(s, m), _Keys(s, m), _View(s, m)],
          PanelKind.speed => [_Pace(s, m), _Speed(s, m), _Music(s, m)],
          PanelKind.look => [_Look(s, m)],
          PanelKind.effects => [_Effects(s, m)],
          PanelKind.compare => [_Compare(s, m)],
        },
      ),
    );
  }
}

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

class _PhotoRow extends StatelessWidget {
  const _PhotoRow(this.s, this.i, this.text, this.actions);
  final Session s;
  final int i;
  final String text;
  final List<Widget> actions;
  @override
  Widget build(BuildContext context) => InkWell(
    onTap: () => s.seekPhoto(i.toDouble()),
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          ClipRRect(
            borderRadius: BorderRadius.circular(3),
            child: Image.file(
              File(s.model!.thumb(i)),
              width: 64,
              height: 32,
              fit: BoxFit.cover,
              errorBuilder: (_, _, _) => const SizedBox(width: 64, height: 32, child: ColoredBox(color: Tone.ridge)),
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Photo ${i + 1}', style: const TextStyle(fontSize: 12.5)),
                Text(text, style: quiet.copyWith(fontSize: 11.5)),
              ],
            ),
          ),
          ...actions,
        ],
      ),
    ),
  );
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
    Widget act(IconData icon, String tip, Color c, VoidCallback f) => IconButton(
      tooltip: tip,
      onPressed: f,
      icon: Icon(icon, size: 18, color: c),
      constraints: const BoxConstraints.tightFor(width: 32, height: 32),
      padding: EdgeInsets.zero,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part(m.review.isEmpty ? 'Nothing to review' : '${m.review.length} to review', [
          Quiet(m.review.isEmpty ? 'Photos that look odd next to their neighbours show up here.' : 'These stay in until you decide.'),
          for (final i in m.review.take(40))
            _PhotoRow(s, i, reasonOf(f!.verdicts[i]), [
              act(Icons.check, 'Keep', Tone.aurora, () => s.decide(i, true)),
              act(Icons.close, 'Leave out', Tone.brake, () => s.decide(i, false)),
            ]),
          if (m.review.length > 40) Quiet('And ${m.review.length - 40} more.'),
          if (m.review.length > 1)
            Padding(
              padding: const EdgeInsets.only(top: 6),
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
            label: 'Brightness jump that counts as odd',
            value: num_(m.edit['threshold']),
            min: 0.02,
            max: 0.6,
            reset: 0.15,
            onChanged: (v) => s.edit({'threshold': v}, label: 'threshold'),
            onEnd: s.settle,
          ),
        ]),
        const Divider(),
        Part(out.isEmpty ? 'No photos left out' : '${out.length} left out', [
          const Quiet('Press X to leave out or bring back the photo under the playhead.'),
          for (final i in out.take(60))
            _PhotoRow(s, i, m.decisions['$i'] == false ? 'Left out by you' : reasonOf(f!.verdicts[i]), [
              if (f!.verdicts[i]['reason'] != 'unreadable')
                act(Icons.undo, 'Bring back', Tone.fog, () => s.decide(i, m.decisions['$i'] == false && f.verdicts[i]['state'] != 'out' ? null : true)),
            ]),
          if (out.length > 60) Quiet('And ${out.length - 60} more.'),
        ]),
        const Divider(),
      ],
    );
  }
}

class _Section extends StatelessWidget {
  const _Section(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) => Part('Section', [
    Text('Photos ${m.from + 1} to ${m.to}, ${m.to - m.from} in total.', style: const TextStyle(fontSize: 13)),
    const Quiet('Drag the white handles in the Photos lane.'),
    Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        SmallButton('Start here', () {
          final p = s.status.value.photo.round();
          if (p < m.to - 1)
            s.edit({
              'section': [p, m.to],
            });
        }),
        SmallButton('End here', () {
          final p = s.status.value.photo.round();
          if (p > m.from)
            s.edit({
              'section': [m.from, p + 1],
            });
        }),
        SmallButton(
          'Use all',
          () => s.edit({
            'section': [0, m.count],
          }),
        ),
      ],
    ),
  ]);
}

class _Gaps extends StatelessWidget {
  const _Gaps(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) {
    final auto = m.raw['gap_auto'] == 'motion' ? 'Motion' : 'Blend';
    final closed = m.raw['closed_gaps'] as int? ?? 0;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Divider(),
        Part('Missing photos', [
          Choice<String?>({null: 'Auto ($auto)', 'blend': 'Blend', 'motion': 'Motion'}, m.edit['gap'] as String?, (v) => s.edit({'gap': v})),
          const Quiet('Rebuilt from the photos before and after. Auto hides good photos, rebuilds them both ways and uses the closer one.'),
          if (closed > 0) Quiet('$closed ${closed == 1 ? 'gap is' : 'gaps are'} longer than 3 photos and closed instead.'),
        ]),
        const Divider(),
        Part('From photo to photo', [
          Choice<String>(const {'crossfade': 'Crossfade', 'hold': 'Hold', 'trail': 'Motion trail', 'flow': 'Flow'}, m.edit['blend'] as String, (v) => s.edit({'blend': v})),
          Quiet(switch (m.edit['blend']) {
            'hold' => 'Every photo stays until the next one.',
            'trail' => 'Moving lights leave a short trail.',
            'flow' => 'Moves things between photos. Best at slow speed.',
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
    final axes = [for (final v in a['axes'] as List) num_(v, 1)];
    void set(Json v, [String? label]) => s.edit({'align': v}, label: label);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Steady picture', [
          Toggle('Line up the photos', a['on'] as bool, (v) => set({'on': v})),
          const SizedBox(height: 6),
          const Text('Lock to', style: TextStyle(fontSize: 13)),
          const SizedBox(height: 6),
          Choice<String>(const {'ground': 'Ground', 'mount': 'Car or tripod', 'outside': 'Outside', 'area': 'Area I draw'}, kind, (k) {
            set({
              'anchor': k == 'area' ? {'kind': 'area', 'x0': 0.4, 'y0': 0.5, 'x1': 0.6, 'y1': 0.65} : {'kind': k},
            });
          }),
          Quiet(switch (kind) {
            'mount' => 'Keeps the car or tripod still while the world moves past.',
            'outside' => 'Keeps the scenery at the horizon still and ignores the car.',
            'area' => 'Draw a box around something that should stay still.',
            _ => 'Keeps everything below the sky still.',
          }),
          if (kind == 'area') AreaPicker(s, anchor),
        ]),
        const Divider(),
        Part('How much', [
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
          SmallButton('Level the horizon', () => s.tool('level', 'Looking for the horizon'), icon: Icons.straighten),
          Dial(
            label: 'Lean forward or back',
            value: num_(m.view['level_pitch']),
            min: -20,
            max: 20,
            reset: 0,
            show: _deg,
            onChanged: (v) => s.edit({
              'view': {'level_pitch': v},
            }, label: 'lp'),
            onEnd: s.settle,
          ),
          Dial(
            label: 'Lean left or right',
            value: num_(m.view['level_roll']),
            min: -20,
            max: 20,
            reset: 0,
            show: _deg,
            onChanged: (v) => s.edit({
              'view': {'level_roll': v},
            }, label: 'lr'),
            onEnd: s.settle,
          ),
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

String _deg(double v) => '${v.toStringAsFixed(1)}°';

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

  @override
  Widget build(BuildContext context) {
    final i = widget.s.status.value.photo.round().clamp(0, widget.s.model!.count - 1);
    return AspectRatio(
      aspectRatio: 2,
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
                    'anchor': {'kind': 'area', 'x0': r.left, 'y0': r.top, 'x1': r.right, 'y1': r.bottom},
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
                  errorBuilder: (_, _, _) => const ColoredBox(color: Tone.ridge),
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
            {for (final e in presets.entries) e.key: e.value.$1},
            p,
            (v) => s.edit({
              'light': {'preset': v},
            }),
          ),
          Quiet(presets[p]!.$2),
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
          if (takes.isEmpty) const Quiet('Press Record, then drag the picture while it plays. Slow the sky down with the speed slider to follow it calmly.'),
          if (takes.length > 1) const Quiet('Where moves overlap, the top one counts.'),
          for (final t in takes) _TakeCard(s, t, front: t == takes.first, open: t.id == (s.selectedTake ?? takes.first.id)),
          if (takes.where((t) => t.enabled).length > 1)
            Dial(
              label: 'Ease from one move to the next',
              value: num_(m.edit['ease']),
              max: 120,
              reset: 12,
              show: (v) => '${v.round()} photos',
              onChanged: (v) => s.edit({'ease': v}, label: 'ease'),
              onEnd: s.settle,
            ),
          const SizedBox(height: 6),
          SmallButton('Follow the aurora', () => s.tool('aurora', 'Following the aurora'), icon: Icons.auto_awesome),
        ]),
        const Divider(),
      ],
    );
  }
}

class _TakeCard extends StatelessWidget {
  const _TakeCard(this.s, this.t, {required this.front, required this.open});
  final Session s;
  final Take t;
  final bool front, open;

  void _set(Json v) => s.run('take', {'id': t.id, ...v});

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
            s.selectedTake = t.id;
            s.seekPhoto(t.from);
            s.refreshScreens();
          },
          child: Row(
            children: [
              Expanded(
                child: Text(t.name, style: TextStyle(fontSize: 13, color: t.enabled ? Tone.snow : Tone.fog)),
              ),
              Text('photos ${t.from.round() + 1} to ${t.to.round() + 1}', style: quiet.copyWith(fontSize: 11)),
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
                Dial(
                  label: 'Smoothing',
                  value: t.smoothing,
                  max: 120,
                  reset: 12,
                  show: (v) => '${(v / 60).toStringAsFixed(2)} s',
                  onChanged: (v) => _set({'smoothing': v}),
                  onEnd: s.settle,
                ),
                Toggle('Use the recorded speed', t.useSpeed, (v) => _set({'use_speed': v}), note: 'Recorded at about ${times(t.speed)}'),
                Wrap(
                  children: [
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
      Part(m.takes.any((t) => t.enabled) ? 'Corrections' : 'Framing points', [
        if (m.keys.isEmpty) const Quiet('Go to a moment, frame it by dragging, then keep it (K). The camera glides between the points.'),
        for (final k in m.keys)
          InkWell(
            onTap: () => s.seekPhoto(num_(k['f'])),
            child: Row(
              children: [
                const Icon(Icons.diamond_outlined, size: 13, color: Tone.twilight),
                const SizedBox(width: 8),
                Expanded(child: Text('Photo ${num_(k['f']).round() + 1}', style: const TextStyle(fontSize: 13))),
                Text('${num_(k['yaw']).round()}°, ${num_(k['pitch']).round()}°', style: quiet.merge(digits)),
                IconButton(
                  tooltip: 'Delete',
                  onPressed: () => s.run('key_delete', {'f': k['f']}),
                  icon: const Icon(Icons.close, size: 15, color: Tone.fog),
                ),
              ],
            ),
          ),
        const SizedBox(height: 6),
        SmallButton('Keep the framing here', () => s.run('key_here'), icon: Icons.add),
      ]),
      const Divider(),
    ],
  );
}

class _View extends StatelessWidget {
  const _View(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) {
    final still = m.takes.every((t) => !t.enabled) && m.keys.isEmpty;
    return Part('View', [
      if (!still) const Quiet('Where the camera rests outside moves and points.'),
      Dial(
        label: 'Zoom',
        value: num_(m.view['fov']),
        min: 15,
        max: 140,
        reset: 80,
        show: (v) => '${v.round()}°',
        onChanged: (v) => s.edit({
          'view': {'fov': v},
        }, label: 'fov'),
        onEnd: s.settle,
      ),
      Dial(
        label: 'Direction',
        value: num_(m.view['yaw']),
        min: -180,
        max: 180,
        reset: 0,
        show: (v) => '${v.round()}°',
        onChanged: (v) => s.edit({
          'view': {'yaw': v},
        }, label: 'yaw'),
        onEnd: s.settle,
      ),
      Dial(
        label: 'Height',
        value: num_(m.view['pitch']),
        min: -90,
        max: 90,
        reset: 10,
        show: (v) => '${v.round()}°',
        onChanged: (v) => s.edit({
          'view': {'pitch': v},
        }, label: 'pitch'),
        onEnd: s.settle,
      ),
    ]);
  }
}

class _Pace extends StatelessWidget {
  const _Pace(this.s, this.m);
  final Session s;
  final Model m;
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Part('Length of the video', [
        Text('${clock(m.duration)} at ${m.rate.toStringAsFixed(1)} photos per second', style: const TextStyle(fontSize: 13).merge(digits)),
        const SizedBox(height: 8),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final v in const [7, 15, 30, 60, 90])
              SmallButton(
                '$v s',
                () => s.edit({
                  'pace': {'length': v},
                }),
              ),
          ],
        ),
        Dial(
          label: 'Photos per second',
          value: log2(m.rate),
          min: 1,
          max: 7,
          reset: log2(30),
          show: (v) => exp2(v).toStringAsFixed(1),
          onChanged: (v) => s.edit({
            'pace': {'rate': exp2(v)},
          }, label: 'pace'),
          onEnd: s.settle,
        ),
        if (m.rate < 12) const Quiet('Few photos for this length. It may look choppy. Flow blending helps.'),
      ]),
      const Divider(),
    ],
  );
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
          Toggle('Use the speed lane', on, (v) {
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
          if (on) const Quiet('Drag points in the Speed lane. Double-click adds one, right-click removes it.'),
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
              'Blocks instead of a curve',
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

class _Music extends StatelessWidget {
  const _Music(this.s, this.m);
  final Session s;
  final Model m;

  Future<void> _pick() async {
    final f = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Music', extensions: ['mp3', 'm4a', 'aac', 'wav', 'flac', 'ogg']),
      ],
    );
    if (f != null) s.tool('song', 'Listening for the beat', {'path': f.path});
  }

  @override
  Widget build(BuildContext context) {
    final song = m.music['path'] as String?;
    final beats = (m.music['beats'] as List).length;
    return Part('Music', [
      if (song == null) ...[
        const Quiet('Adds a song to the export and can cut the speed to its beat.'),
        SmallButton('Choose a song', _pick, icon: Icons.music_note),
      ] else ...[
        Row(
          children: [
            Expanded(
              child: Text(song.split(RegExp(r'[/\\]')).last, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
            ),
            IconButton(
              tooltip: 'Remove the song',
              onPressed: () => s.edit({
                'music': {'path': null, 'beats': <double>[], 'offset': 0},
              }),
              icon: const Icon(Icons.close, size: 16, color: Tone.fog),
            ),
          ],
        ),
        Text(beats < 2 ? 'No clear beat was found.' : '$beats beats found', style: quiet),
        Dial(
          label: 'Start in the song',
          value: num_(m.music['offset']),
          max: 180,
          reset: 0,
          show: clock,
          onChanged: (v) => s.edit({
            'music': {'offset': v},
          }, label: 'offset'),
          onEnd: s.settle,
        ),
        if (beats > 1) ...[
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final (name, n) in const [('Rush every beat', 1), ('Every 2nd', 2), ('Every 4th', 4)])
                SmallButton(name, () => s.tool('beats', 'Matching the beat', {'every': n, 'depth': 0.8})),
            ],
          ),
        ],
        Toggle(
          'Leave the song out of the export',
          m.music['mute'] as bool,
          (v) => s.edit({
            'music': {'mute': v},
          }),
          note: 'For adding it later in another app',
        ),
      ],
    ]);
  }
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
    final f = await openFile(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'Colour table', extensions: ['cube']),
      ],
    );
    if (f != null)
      s.edit({
        'look': {'lut': f.path, 'lut_amount': 1},
      });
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
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final e in looks.entries) SmallButton(e.key, () => s.edit({'look': e.value})),
            ],
          ),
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
                IconButton(
                  tooltip: 'Remove',
                  onPressed: () => s.edit({
                    'look': {'lut': null},
                  }),
                  icon: const Icon(Icons.close, size: 16, color: Tone.fog),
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

class _Effects extends StatefulWidget {
  const _Effects(this.s, this.m);
  final Session s;
  final Model m;
  @override
  State<_Effects> createState() => _EffectsState();
}

class _EffectsState extends State<_Effects> {
  late final _place = TextEditingController(text: widget.m.fx['place'] as String);

  @override
  void dispose() {
    _place.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final (s, fx) = (widget.s, widget.m.fx);
    void set(Json v, [String? label]) => s.edit({'fx': v}, label: label);
    final trails = num_(fx['star_trails']);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('Stars', [
          Dial(
            label: 'Star trails building up',
            value: trails,
            max: 240,
            reset: 0,
            show: (v) => v < 1 ? 'Off' : '${v.round()} photos long',
            onChanged: (v) => set({'star_trails': v.round()}, 'trails'),
            onEnd: s.settle,
          ),
        ]),
        const Divider(),
        Part('Clean up', [
          Dial(
            label: 'Less noise',
            value: num_(fx['denoise']),
            max: 6,
            divisions: 6,
            reset: 0,
            show: (v) => v < 1 ? 'Off' : 'Averages ${v.round() * 2 + 1} photos',
            onChanged: (v) => set({'denoise': v.round()}, 'denoise'),
            onEnd: s.settle,
          ),
          Toggle(
            'Remove people and cars passing by',
            fx['remove_passing'] as bool,
            (v) => set({'remove_passing': v}),
            note: 'Hides what is only there for a moment, below the horizon',
          ),
          if (widget.m.is360)
            Dial(
              label: 'Cover the tripod or car',
              value: num_(fx['patch_below']),
              max: 60,
              reset: 0,
              show: (v) => v < 1 ? 'Off' : '${v.round()}° around straight down',
              onChanged: (v) => set({'patch_below': v < 1 ? 0 : v}, 'patch'),
              onEnd: s.settle,
            ),
        ]),
        const Divider(),
        Part('On the picture', [
          Toggle('Clock', fx['clock'] as bool, (v) => set({'clock': v}), note: 'When each photo was taken'),
          Toggle('Moon phase', fx['moon'] as bool, (v) => set({'moon': v})),
          const SizedBox(height: 6),
          TextField(
            controller: _place,
            style: const TextStyle(fontSize: 13),
            decoration: const InputDecoration(labelText: 'Place', isDense: true, border: OutlineInputBorder()),
            onChanged: (v) => set({'place': v}, 'place'),
            onEditingComplete: () {
              s.settle();
              FocusScope.of(context).unfocus();
            },
          ),
        ]),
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

  Session get s => widget.s;

  Future<void> _picture(String kind) async {
    setState(() {
      _busy = true;
      _kind = kind;
    });
    final at = kind == 'slice' ? s.status.value.yaw : _dir;
    try {
      final r = await s.engine.callSlow('picture', {'kind': kind, 'at': at}) as Json;
      if (mounted) setState(() => _file = r['file'] as String);
    } on EngineError catch (e) {
      s.notice.value = e.message;
    }
    if (mounted) setState(() => _busy = false);
  }

  @override
  Widget build(BuildContext context) {
    final how = s.compare;
    final mode = how['mode'] as String;
    final here = s.status.value.photo.round();
    final with_ = how['with'] as int? ?? here;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Part('On the picture', [
          Choice<String>(const {'off': 'Off', 'split': 'Two photos', 'difference': 'Difference', 'before': 'Before and after'}, mode, (v) {
            s.setCompare(switch (v) {
              'split' => {'mode': v, 'with': with_, 'at': 0.5},
              'difference' => {'mode': v, 'with': with_, 'boost': 4},
              'before' => {'mode': v, 'at': 0.5},
              _ => {'mode': 'off'},
            });
          }),
          Quiet(switch (mode) {
            'split' => 'The playhead on the left, photo ${with_ + 1} on the right. Drag the divider.',
            'difference' => 'Black means no difference from photo ${with_ + 1}.',
            'before' => 'The untouched photo on the right.',
            _ => 'Checks how steady and even the result is.',
          }),
          if (mode == 'split' || mode == 'difference') SmallButton('Compare with the photo here', () => s.setCompare({...how, 'with': s.status.value.photo.round()})),
          if (mode == 'difference')
            Dial(label: 'Make differences stronger', value: num_(how['boost']), min: 1, max: 16, reset: 4, show: times, onChanged: (v) => s.setCompare({...how, 'boost': v})),
        ]),
        const Divider(),
        Part('The whole night at once', [
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [SmallButton('Sky strip', _busy ? null : () => _picture('sky')), SmallButton('Time slice', _busy ? null : () => _picture('slice'))],
          ),
          if (_busy) const Padding(padding: EdgeInsets.symmetric(vertical: 10), child: LinearProgressIndicator(minHeight: 2)),
          if (_file != null && !_busy) ...[
            const SizedBox(height: 8),
            _PictureStrip(s, _file!),
            Quiet(
              _kind == 'sky'
                  ? 'Time runs left to right, straight up is at the top. Click to go there.'
                  : 'Every column is a later photo, seen in the direction of the preview. Click to go there.',
            ),
          ],
          if (_kind == 'sky')
            Dial(
              label: 'Direction',
              value: _dir,
              min: -1,
              max: 360,
              reset: -1,
              show: (v) => v < 0 ? 'All around' : '${v.round()}°',
              onChanged: (v) => setState(() => _dir = v < 0 ? -1 : v),
              onEnd: () => _picture('sky'),
            ),
        ]),
        if (s.frames case final f?) ...[
          const Divider(),
          Part('Graphs', [
            Graph([(f.sky, Tone.aurora, 'Sky'), (f.ground, Tone.fog, 'Ground'), (f.luma, Tone.snow, 'Whole photo')], s: s, title: 'Brightness'),
            Graph([(f.yaw, Tone.twilight, 'Sideways'), (f.pitch, Tone.aurora, 'Up and down'), (f.roll, Tone.lamp, 'Rotation')], s: s, title: 'Movement in degrees'),
            Graph([(f.match, Tone.twilight, 'Match'), (f.sharp, Tone.lamp, 'Sharpness')], s: s, title: 'Match and sharpness'),
          ]),
        ],
      ],
    );
  }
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
            Image.file(File(file), width: c.maxWidth, height: 120, fit: BoxFit.fill),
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
