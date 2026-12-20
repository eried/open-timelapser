/// Colours, type and the few controls shared by all panels.
library;

import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

/// Named after what they show: the night outside, and the things in it.
abstract final class Tone {
  static const dusk = Color(0xFF171B22); // window
  static const slate = Color(0xFF1F252E); // panels
  static const ridge = Color(0xFF2B333F); // raised, borders
  static const fog = Color(0xFF8D99AA); // quiet text
  static const snow = Color(0xFFE9EDF2); // text
  static const lamp = Color(0xFFF3AE4B); // playhead, main action
  static const aurora = Color(0xFF63CFA0); // light and sky
  static const twilight = Color(0xFF91A4F2); // camera moves
  static const brake = Color(0xFFEF6F61); // excluded, recording
}

ThemeData appTheme() {
  const scheme = ColorScheme.dark(
    primary: Tone.lamp,
    onPrimary: Color(0xFF2A1C05),
    secondary: Tone.twilight,
    surface: Tone.slate,
    onSurface: Tone.snow,
    error: Tone.brake,
    outline: Tone.ridge,
  );
  final base = ThemeData(colorScheme: scheme, scaffoldBackgroundColor: Tone.dusk, visualDensity: VisualDensity.compact);
  return base.copyWith(
    textTheme: base.textTheme.apply(bodyColor: Tone.snow, displayColor: Tone.snow),
    dividerTheme: const DividerThemeData(color: Tone.ridge, space: 1),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? const Color(0xFF2A1C05) : Tone.snow),
      trackColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? Tone.lamp : Tone.ridge),
      trackOutlineColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? Tone.lamp : Tone.fog),
    ),
    tooltipTheme: const TooltipThemeData(waitDuration: Duration(milliseconds: 500)),
    snackBarTheme: const SnackBarThemeData(
      backgroundColor: Tone.ridge,
      contentTextStyle: TextStyle(color: Tone.snow),
      behavior: SnackBarBehavior.floating,
    ),
    dialogTheme: const DialogThemeData(
      backgroundColor: Tone.slate,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
    ),
  );
}

const digits = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);
const quiet = TextStyle(color: Tone.fog, fontSize: 12.5, height: 1.35);

String clock(double seconds) {
  final s = seconds.isFinite ? seconds : 0.0;
  final m = s ~/ 60;
  return '$m:${(s % 60).toStringAsFixed(1).padLeft(4, '0')}';
}

String times(double v) => '${v.toStringAsFixed(v < 1 ? 2 : 1)}x';

/// A titled part of a side panel.
class Part extends StatelessWidget {
  const Part(this.title, this.children, {super.key, this.trailing});
  final String title;
  final List<Widget> children;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 14, 16, 10),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Expanded(
              child: Text(title, style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
            ),
            ?trailing,
          ],
        ),
        const SizedBox(height: 6),
        ...children,
      ],
    ),
  );
}

/// A labelled slider. Double-click on the label goes back to [reset].
class Dial extends StatelessWidget {
  const Dial({super.key, required this.label, required this.value, required this.onChanged, this.onEnd, this.min = 0, this.max = 1, this.reset, this.show, this.divisions});
  final String label;
  final double value, min, max;
  final double? reset;
  final int? divisions;
  final String Function(double)? show;
  final ValueChanged<double>? onChanged;
  final VoidCallback? onEnd;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      GestureDetector(
        onDoubleTap: reset == null || onChanged == null
            ? null
            : () {
                onChanged!(reset!);
                onEnd?.call();
              },
        child: Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Row(
            children: [
              Expanded(child: Text(label, style: const TextStyle(fontSize: 13))),
              Text(show?.call(value) ?? '${(value * 100).round()}%', style: quiet.merge(digits)),
            ],
          ),
        ),
      ),
      SizedBox(
        height: 26,
        child: SpokenSlider(
          label: label,
          value: value.clamp(min, max),
          min: min,
          max: max,
          divisions: divisions,
          onChanged: onChanged,
          onEnd: onEnd,
          show: show ?? (v) => '${(v * 100).round()}%',
        ),
      ),
    ],
  );
}

/// A slider that fills from zero, works with arrow keys and describes itself to screen
/// readers. Flutter's own keeps an overlay open that breaks the accessibility tree on
/// Windows.
class SpokenSlider extends StatefulWidget {
  const SpokenSlider({super.key, required this.label, required this.value, required this.min, required this.max, required this.show, this.onChanged, this.onEnd, this.divisions});
  final String label;
  final double value, min, max;
  final int? divisions;
  final String Function(double) show;
  final ValueChanged<double>? onChanged;
  final VoidCallback? onEnd;
  @override
  State<SpokenSlider> createState() => _SpokenSliderState();
}

class _SpokenSliderState extends State<SpokenSlider> {
  static const _inset = 10.0;
  bool _focused = false;

  double _snap(double v) {
    final w = widget;
    if (w.divisions case final n?) v = w.min + ((v - w.min) / (w.max - w.min) * n).round() / n * (w.max - w.min);
    return v.clamp(w.min, w.max);
  }

  void _go(double x, double width) => widget.onChanged!(_snap(widget.min + ((x - _inset) / math.max(1, width - 2 * _inset)).clamp(0.0, 1.0) * (widget.max - widget.min)));

  void _step(int by) {
    widget.onChanged!(_next(by));
    widget.onEnd?.call();
  }

  double _next(int by) => _snap(widget.value + by * (widget.max - widget.min) / (widget.divisions ?? 50));

  @override
  Widget build(BuildContext context) {
    final w = widget;
    final on = w.onChanged != null;
    return Semantics(
      slider: true,
      enabled: on,
      label: w.label,
      value: w.show(w.value),
      increasedValue: w.show(_next(1)),
      decreasedValue: w.show(_next(-1)),
      onIncrease: on ? () => _step(1) : null,
      onDecrease: on ? () => _step(-1) : null,
      child: Focus(
        canRequestFocus: on,
        onFocusChange: (v) => setState(() => _focused = v),
        onKeyEvent: (_, e) {
          final by = switch (e.logicalKey) {
            LogicalKeyboardKey.arrowRight || LogicalKeyboardKey.arrowUp => 1,
            LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.arrowDown => -1,
            _ => 0,
          };
          if (by == 0 || e is KeyUpEvent || !on) return KeyEventResult.ignored;
          _step(by);
          return KeyEventResult.handled;
        },
        child: LayoutBuilder(
          builder: (context, c) => GestureDetector(
            excludeFromSemantics: true,
            behavior: HitTestBehavior.opaque,
            onTapUp: on
                ? (d) {
                    _go(d.localPosition.dx, c.maxWidth);
                    w.onEnd?.call();
                  }
                : null,
            onHorizontalDragStart: on ? (d) => _go(d.localPosition.dx, c.maxWidth) : null,
            onHorizontalDragUpdate: on ? (d) => _go(d.localPosition.dx, c.maxWidth) : null,
            onHorizontalDragEnd: on ? (_) => w.onEnd?.call() : null,
            child: CustomPaint(
              size: Size(c.maxWidth, 26),
              painter: _Track((w.value - w.min) / (w.max - w.min), w.min < 0 && w.max > 0 ? -w.min / (w.max - w.min) : 0, _focused, _inset),
            ),
          ),
        ),
      ),
    );
  }
}

class _Track extends CustomPainter {
  _Track(this.at, this.zero, this.focused, this.inset);
  final double at, zero, inset;
  final bool focused;

  @override
  void paint(Canvas canvas, Size size) {
    final y = size.height / 2;
    double x(double v) => inset + v.clamp(0.0, 1.0) * (size.width - 2 * inset);
    final pen = Paint()
      ..strokeWidth = 3
      ..strokeCap = StrokeCap.round;
    canvas.drawLine(Offset(x(0), y), Offset(x(1), y), pen..color = Tone.ridge);
    canvas.drawLine(Offset(x(zero), y), Offset(x(at), y), pen..color = Tone.lamp);
    if (zero > 0) canvas.drawRect(Rect.fromCenter(center: Offset(x(zero), y), width: 2, height: 9), Paint()..color = Tone.fog);
    if (focused) canvas.drawCircle(Offset(x(at), y), 10, Paint()..color = Tone.lamp.withValues(alpha: 0.35));
    canvas.drawCircle(Offset(x(at), y), 6, Paint()..color = Tone.snow);
  }

  @override
  bool shouldRepaint(_Track o) => at != o.at || zero != o.zero || focused != o.focused;
}

class Toggle extends StatelessWidget {
  const Toggle(this.label, this.value, this.onChanged, {super.key, this.note});
  final String label;
  final String? note;
  final bool value;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) => MergeSemantics(
    child: InkWell(
      onTap: () => onChanged(!value),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(label, style: const TextStyle(fontSize: 13)),
                  if (note != null) Text(note!, style: quiet),
                ],
              ),
            ),
            const SizedBox(width: 8),
            SizedBox(
              height: 28,
              child: FittedBox(
                child: Switch(value: value, onChanged: onChanged),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// One choice out of a few.
class Choice<T> extends StatelessWidget {
  const Choice(this.options, this.value, this.onChanged, {super.key});
  final Map<T, String> options;
  final T value;
  final ValueChanged<T> onChanged;

  @override
  Widget build(BuildContext context) => Wrap(
    spacing: 6,
    runSpacing: 6,
    children: [
      for (final o in options.entries)
        Semantics(
          selected: o.key == value,
          button: true,
          child: Material(
            color: o.key == value ? Tone.lamp : Tone.ridge,
            borderRadius: BorderRadius.circular(5),
            child: InkWell(
              borderRadius: BorderRadius.circular(5),
              onTap: () => onChanged(o.key),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                child: Text(
                  o.value,
                  style: TextStyle(fontSize: 12.5, color: o.key == value ? const Color(0xFF2A1C05) : Tone.snow, fontWeight: o.key == value ? FontWeight.w600 : FontWeight.w400),
                ),
              ),
            ),
          ),
        ),
    ],
  );
}

class Quiet extends StatelessWidget {
  const Quiet(this.text, {super.key});
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Text(text, style: quiet),
  );
}

/// An icon button for scrolling lists. No tooltip, because its overlay breaks the
/// accessibility tree on Windows when it scrolls away. Screen readers get the label.
class ListIcon extends StatelessWidget {
  const ListIcon(this.icon, this.label, this.onPressed, {super.key, this.color = Tone.fog});
  final IconData icon;
  final String label;
  final Color color;
  final VoidCallback onPressed;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: label,
    child: InkResponse(
      radius: 18,
      onTap: onPressed,
      child: SizedBox.square(dimension: 32, child: Icon(icon, size: 17, color: color)),
    ),
  );
}

class SmallButton extends StatelessWidget {
  const SmallButton(this.label, this.onPressed, {super.key, this.icon});
  final String label;
  final IconData? icon;
  final VoidCallback? onPressed;
  @override
  Widget build(BuildContext context) {
    final style = OutlinedButton.styleFrom(
      foregroundColor: Tone.snow,
      side: const BorderSide(color: Tone.ridge),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5)),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      textStyle: const TextStyle(fontSize: 12.5),
    );
    return icon == null
        ? OutlinedButton(style: style, onPressed: onPressed, child: Text(label))
        : OutlinedButton.icon(style: style, onPressed: onPressed, icon: Icon(icon, size: 16), label: Text(label));
  }
}
