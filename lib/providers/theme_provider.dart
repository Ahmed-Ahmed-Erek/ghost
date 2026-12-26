import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class ThemeModeNotifier extends Notifier<ThemeMode> {
  @override
  ThemeMode build() => ThemeMode.dark;
  void setMode(ThemeMode mode) => state = mode;
}

final themeModeProvider = NotifierProvider<ThemeModeNotifier, ThemeMode>(ThemeModeNotifier.new);

final themeProvider = Provider<ThemeData>((ref) {
  final mode = ref.watch(themeModeProvider);
  final isDark = mode == ThemeMode.dark;
  const primary = Color(0xFF00E5FF);
  const bg = Color(0xFF0A0A0A);
  const card = Color(0xFF121212);
  final textColor = isDark ? Colors.white : Colors.black;

  return ThemeData(
    useMaterial3: true,
    brightness: isDark ? Brightness.dark : Brightness.light,
    colorSchemeSeed: primary,
    scaffoldBackgroundColor: isDark ? bg : const Color(0xFFF2F2F7),
    appBarTheme: AppBarTheme(
      backgroundColor: isDark ? bg.withValues(alpha: 0.8) : Colors.white.withValues(alpha: 0.8),
      foregroundColor: textColor,
      elevation: 0,
    ),
    cardTheme: CardThemeData(
      color: isDark ? card : Colors.white,
      elevation: 2,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
    ),
    navigationBarTheme: NavigationBarThemeData(
      indicatorColor: primary.withValues(alpha: 0.16),
      backgroundColor: isDark ? card : Colors.white,
      labelTextStyle: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return const TextStyle(color: primary, fontWeight: FontWeight.bold);
        }
        return TextStyle(color: isDark ? Colors.white54 : Colors.black54);
      }),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: isDark ? const Color(0xFF1C1C1E) : const Color(0xFFE5E5EA),
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(16), borderSide: BorderSide.none),
    ),
  );
});
