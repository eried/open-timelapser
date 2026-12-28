/// Exact values for the Timing lane: every point, its speed, and how it gets to the next.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'ease.dart';
import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// The speed the Timing lane has at a photo, so a point added there changes nothing yet.
double laneSpeed(Session s, double f) {
  final c = s.curves?.track;
  final n = s.model?.count ?? 0;
  return c == null || c.isEmpty || n < 2 ? 1 : c[(f / (n - 1) * (c.length - 1)).round().clamp(0, c.length - 1)].clamp(0.05, 20.0);
}

/// Where in [list] the playhead stands, the nearest within half a photo, or -1.
int atPlayhead(List<Json> list, double photo) {
  var (best, far) = (-1, 0.5);
  for (final (i, p) in list.indexed) {
    final d = (num_(p['f']) - photo).abs();
    if (d <= far) (best, far) = (i, d);
  }
  return best;
}

class TimingEditor extends StatefulWidget {
  const TimingEditor(this.s, {super.key, this.at});
  final Session s;

  /// The photo of the point to show first.
  final double? at;

  @override
  State<TimingEditor> createState() => _TimingEditorState();
}

class _TimingEditorState extends State<TimingEditor> {
  Session get s => widget.s;
  Json get speed => s.model!.speed;
  List<Json> get points => [for (final p in speed['points'] as List) Map<String, dynamic>.from(p as Map)];

  void _save(List<Json> pts) {
    pts.sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
    s.edit({
      'speed': {'enabled': true, 'points': pts},
    }, label: 'timing');
    s.settle();
    setState(() {});
  }

  void _change(int i, String k, Object? v) {
    final pts = points;
    if (v == null) {
      pts[i].remove(k);
    } else {
      pts[i][k] = v;
    }
    _save(pts);
  }

  /// The photo a new point would go to.
  double get _here => s.status.value.photo.roundToDouble().clamp(s.model!.from.toDouble(), s.model!.to - 1.0);

  void _add() => _save(points..add({'f': _here, 'speed': laneSpeed(s, _here)}));

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: s,
    builder: (context, _) {
      final m = s.model;
      if (m == null) return const SizedBox();
      final pts = points;
      final steps = speed['steps'] == true;
      return Dialog(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 620, maxHeight: 640),
          child: Padding(
            padding: const EdgeInsets.all(22),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text('Timing', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
                const Quiet('Each point sets the speed from its photo on. The last column says how it gets to the next point.'),
                const SizedBox(height: 10),
                Wrap(
                  spacing: 10,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    const Text('Between points, unless set', style: TextStyle(fontSize: 13)),
                    Choice<bool>({false: eases['smooth']!, true: eases['block']!}, steps, (v) {
                      s.edit({
                        'speed': {'steps': v},
                      });
                      setState(() {});
                    }),
                  ],
                ),
                const SizedBox(height: 12),
                if (pts.isEmpty) const Quiet('No points yet: the video runs at one speed.'),
                Flexible(
                  child: _Wide(
                    min: 470,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (pts.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 4),
                            child: Row(
                              children: [
                                for (final (t, w) in const [('Photo', 90.0), ('Speed', 100.0), ('To the next point', 0.0)])
                                  w == 0
                                      ? Expanded(child: Text(t, style: quiet))
                                      : SizedBox(
                                          width: w,
                                          child: Text(t, style: quiet),
                                        ),
                                const SizedBox(width: 72),
                              ],
                            ),
                          ),
                        Flexible(
                          child: ListView(
                            shrinkWrap: true,
                            children: [
                              for (final (i, p) in pts.indexed)
                                _Row(
                                  key: ValueKey('${p['f']}-$i'),
                                  lit: _same(p['f'], widget.at),
                                  onGo: () => s.seekPhoto(num_(p['f'])),
                                  p: p,
                                  last: i == pts.length - 1,
                                  min: m.from.toDouble(),
                                  max: (m.to - 1).toDouble(),
                                  onPhoto: (v) => _change(i, 'f', v),
                                  onSpeed: (v) => _change(i, 'speed', v),
                                  onEase: (v) => _change(i, 'ease', v),
                                  onRemove: () => _save(points..removeAt(i)),
                                ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                Wrap(
                  alignment: WrapAlignment.spaceBetween,
                  runSpacing: 8,
                  children: [
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        // One that is there already keeps its speed.
                        ValueListenableBuilder(
                          valueListenable: s.status,
                          builder: (context, _, _) => SmallButton('Add at the playhead', atPlayhead(pts, _here) < 0 ? _add : null, icon: Icons.add),
                        ),
                        if (pts.length > 1) SmallButton('Remove all', () => _save([]), icon: Icons.delete_outline),
                      ],
                    ),
                    FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
                  ],
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class _Row extends StatelessWidget {
  const _Row({
    super.key,
    required this.p,
    required this.lit,
    required this.onGo,
    required this.last,
    required this.min,
    required this.max,
    required this.onPhoto,
    required this.onSpeed,
    required this.onEase,
    required this.onRemove,
  });
  final Json p;
  final bool last, lit;
  final VoidCallback onGo;
  final double min, max;
  final ValueChanged<double> onPhoto, onSpeed;
  final ValueChanged<String?> onEase;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) => _Lit(
    lit,
    child: Row(
      children: [
        SizedBox(
          width: 82,
          child: NumberField(label: 'Photo', value: num_(p['f']) + 1, digits: 0, onDone: (v) => onPhoto((v - 1).clamp(min, max))),
        ),
        const SizedBox(width: 8),
        SizedBox(
          width: 92,
          child: NumberField(label: 'Speed', value: num_(p['speed'], 1), digits: 2, suffix: 'x', onDone: (v) => onSpeed(v.clamp(0.05, 20))),
        ),
        const SizedBox(width: 8),
        Expanded(
          child: last
              ? Text('Last point: this speed to the end', style: quiet)
              : DropdownButton<String?>(
                  isExpanded: true,
                  value: p['ease'] as String?,
                  items: [
                    for (final e in eases.entries)
                      DropdownMenuItem(
                        value: e.key,
                        child: Row(
                          children: [
                            EaseIcon(e.key),
                            const SizedBox(width: 8),
                            Flexible(
                              child: Text(e.value, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
                            ),
                          ],
                        ),
                      ),
                  ],
                  onChanged: onEase,
                ),
        ),
        GoButton('Go to this point', onGo),
        ListIcon(Icons.close, 'Remove this point', onRemove),
      ],
    ),
  );
}

/// A number typed exactly. Applied on Enter or when leaving the field.
class NumberField extends StatefulWidget {
  const NumberField({super.key, required this.label, required this.value, required this.digits, required this.onDone, this.suffix, this.signed = false, this.presets = const {}});
  final String label;

  /// Values offered in a menu at the end of the field, with their names.
  final Map<double, String> presets;
  final double value;
  final int digits;
  final String? suffix;
  final bool signed;
  final ValueChanged<double> onDone;

  @override
  State<NumberField> createState() => _NumberFieldState();
}

class _NumberFieldState extends State<NumberField> {
  late final _c = TextEditingController(text: _now);
  final _focus = FocusNode();
  Timer? _after;
  String get _now => widget.value.toStringAsFixed(widget.digits);

  /// Something was typed and not used yet.
  bool _typed = false;

  @override
  void initState() {
    super.initState();
    _focus.addListener(() {
      if (!_focus.hasFocus) _apply();
    });
  }

  @override
  void didUpdateWidget(NumberField old) {
    super.didUpdateWidget(old);
    // Changed from elsewhere, such as a preset: show it, unless it is being typed.
    if (old.value != widget.value && !_typed) _c.text = _now;
  }

  void _apply() {
    final v = _typed ? double.tryParse(_c.text.replaceAll(',', '.')) : null;
    _typed = false;
    if (v != null && v.isFinite && (v - widget.value).abs() > 1e-6) {
      widget.onDone(v);
      // What can't be had changes nothing, and then the field says what counts.
      _after?.cancel();
      _after = Timer(const Duration(milliseconds: 400), () {
        if (!_typed && _c.text != _now) _c.text = _now;
      });
    } else if (!(_after?.isActive ?? false)) {
      _c.text = _now;
    }
  }

  @override
  void dispose() {
    _after?.cancel();
    _c.dispose();
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Semantics(label: widget.label, child: _field());

  Widget _field() => TextField(
    controller: _c,
    focusNode: _focus,
    style: const TextStyle(fontSize: 14),
    keyboardType: TextInputType.numberWithOptions(decimal: true, signed: widget.signed),
    inputFormatters: [FilteringTextInputFormatter.allow(widget.signed ? RegExp(r'[-0-9.,]') : RegExp(r'[0-9.,]'))],
    decoration: InputDecoration(
      isDense: true,
      border: const OutlineInputBorder(),
      suffixText: widget.suffix,
      suffixIcon: widget.presets.isEmpty
          ? null
          : PopupMenuButton<double>(
              tooltip: 'Choose a ${widget.label.toLowerCase()}',
              icon: const Icon(Icons.arrow_drop_down),
              // What is chosen wins over what was typed before.
              onSelected: (v) {
                _after?.cancel();
                _typed = false;
                _c.text = v.toStringAsFixed(widget.digits);
                _focus.unfocus();
                widget.onDone(v);
              },
              itemBuilder: (_) => [for (final e in widget.presets.entries) PopupMenuItem(value: e.key, child: Text(e.value))],
            ),
    ),
    onChanged: (_) => _typed = true,
    onSubmitted: (_) => _apply(),
    // On a phone a touch elsewhere would leave it open, and what was typed unused.
    onTapOutside: (_) => _focus.unfocus(),
  );
}

/// Exact values for the Camera lane's keyframes: where each turns the view, and how it moves on.
class KeysEditor extends StatefulWidget {
  const KeysEditor(this.s, {super.key, this.at});
  final Session s;

  /// The photo of the keyframe to show first.
  final double? at;

  @override
  State<KeysEditor> createState() => _KeysEditorState();
}

class _KeysEditorState extends State<KeysEditor> {
  Session get s => widget.s;
  List<Json> get keys => [for (final k in s.model!.keys) Map<String, dynamic>.from(k)];

  void _save(List<Json> ks) {
    ks.sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
    s.edit({'keys': ks}, label: 'keyframes');
    s.settle();
    setState(() {});
  }

  void _change(int i, String k, Object? v) {
    final ks = keys;
    v == null ? ks[i].remove(k) : ks[i][k] = v;
    _save(ks);
  }

  /// How it gets to the next one, and how often around on the way.
  Widget _way(int i, Json k) {
    final now = num_(k['turns']).round();
    final more = turnsBeside(now);
    Widget line(Widget icon, String text, [Widget? more]) => Row(
      children: [
        icon,
        const SizedBox(width: 8),
        Flexible(
          child: Text(text, style: const TextStyle(fontSize: 13), overflow: TextOverflow.ellipsis),
        ),
        ?more,
      ],
    );
    final way = now == 0 ? null : Icon(turnIcon(now), size: 16, color: Tone.lamp);
    final around = switch (now.abs()) {
      0 => '',
      1 => ', once around',
      final n => ', $n times around',
    };
    return DropdownButton<String?>(
      isExpanded: true,
      value: keyEases.containsKey(k['ease']) ? k['ease'] as String? : null,
      items: [
        for (final e in keyEases.entries) DropdownMenuItem(value: e.key, child: line(EaseIcon(e.key), e.value)),
        for (final e in more.entries) DropdownMenuItem(value: '${e.key}', child: line(Icon(turnIcon(e.key), size: 17, color: Tone.fog), e.value)),
      ],
      selectedItemBuilder: (_) => [
        for (final e in keyEases.entries) line(EaseIcon(e.key), '${e.value}$around', way),
        for (final _ in more.keys) const SizedBox(),
      ],
      onChanged: (v) {
        final turns = int.tryParse(v ?? '');
        turns == null ? _change(i, 'ease', v) : _change(i, 'turns', turns == 0 ? null : turns);
      },
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: s,
    builder: (context, _) {
      final m = s.model;
      if (m == null) return const SizedBox();
      final ks = keys;
      Widget head(String t, double w) => SizedBox(
        width: w,
        child: Text(t, style: quiet),
      );
      return Dialog(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 880, maxHeight: 640),
          child: Padding(
            padding: const EdgeInsets.all(22),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text('Framing keyframes', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
                const Quiet('Each keyframe adds to the move, or to the view where there is none. Zoom multiplies it.'),
                const SizedBox(height: 12),
                if (ks.isEmpty) const Quiet('No keyframes yet. Turn the picture and press Add keyframe in the Framing panel.'),
                Flexible(
                  child: _Wide(
                    min: 800,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (ks.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 4),
                            child: Row(
                              children: [
                                head('Photo', 78),
                                head('Sideways', 86),
                                head('Up, down', 86),
                                head('Tilt', 78),
                                head('Zoom', 78),
                                head('Warmth', 78),
                                Expanded(child: Text('To the next keyframe', style: quiet)),
                                const SizedBox(width: 72),
                              ],
                            ),
                          ),
                        Flexible(
                          child: ListView(
                            shrinkWrap: true,
                            children: [
                              for (final (i, k) in ks.indexed)
                                _Lit(
                                  _same(k['f'], widget.at),
                                  key: ValueKey('${k['f']}-$i'),
                                  child: Row(
                                    children: [
                                      for (final (field, name, w, digits, suffix, get, put) in <(String, String, double, int, String?, double Function(), double Function(double))>[
                                        ('f', 'Photo', 70, 0, null, () => num_(k['f']) + 1, (v) => (v - 1).clamp(m.from.toDouble(), (m.to - 1).toDouble())),
                                        ('yaw', 'Sideways', 78, 1, '°', () => num_(k['yaw']), (v) => (v + 180) % 360 - 180),
                                        ('pitch', 'Up, down', 78, 1, '°', () => num_(k['pitch']), (v) => v.clamp(-720, 720)),
                                        ('roll', 'Tilt', 70, 1, '°', () => num_(k['roll']), (v) => v.clamp(-180, 180)),
                                        ('zoom', 'Zoom', 70, 2, 'x', () => math.pow(2, num_(k['zoom'])).toDouble(), (v) => math.log(v.clamp(0.1, 64)) / math.ln2),
                                        // As in the Colour panel.
                                        ('warmth', 'Warmth', 70, 0, null, () => num_(k['warmth']) * 100, (v) => v.clamp(-100, 100) / 100),
                                      ]) ...[
                                        SizedBox(
                                          width: w,
                                          child: NumberField(
                                            label: name,
                                            value: get(),
                                            digits: digits,
                                            suffix: suffix,
                                            signed: field != 'f' && field != 'zoom',
                                            onDone: (v) => _change(i, field, put(v)),
                                          ),
                                        ),
                                        const SizedBox(width: 8),
                                      ],
                                      Expanded(
                                        child: i == ks.length - 1
                                            ? Text('Last keyframe', style: quiet)
                                            : _way(i, k),
                                      ),
                                      GoButton('Go to this keyframe', () => s.seekPhoto(num_(k['f']))),
                                      ListIcon(Icons.close, 'Remove this keyframe', () => _save(keys..removeAt(i))),
                                    ],
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    if (ks.length > 1) SmallButton('Remove all', () => _save([]), icon: Icons.delete_outline),
                    const Spacer(),
                    FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
                  ],
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

bool _same(Object? f, double? at) => at != null && (num_(f) - at).abs() < 0.01;

/// A line of a table. The one that was asked for stands out, and is scrolled to.
class _Lit extends StatefulWidget {
  const _Lit(this.on, {super.key, required this.child});
  final bool on;
  final Widget child;
  @override
  State<_Lit> createState() => _LitState();
}

class _LitState extends State<_Lit> {
  @override
  void initState() {
    super.initState();
    if (!widget.on) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) Scrollable.ensureVisible(context, alignment: 0.4);
    });
  }

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(vertical: 3, horizontal: 2),
    decoration: widget.on ? BoxDecoration(color: Tone.lamp.withValues(alpha: 0.14), borderRadius: BorderRadius.circular(5)) : null,
    child: widget.child,
  );
}

/// Keeps a table at its width on narrow screens, scrolling sideways instead of squeezing.
class _Wide extends StatelessWidget {
  const _Wide({required this.min, required this.child});
  final double min;
  final Widget child;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => box.maxWidth >= min
        ? child
        : SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: SizedBox(width: min, child: child),
          ),
  );
}
