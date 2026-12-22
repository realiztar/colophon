package dev.colophon;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.widget.RemoteViews;
import java.time.LocalDate;

/** A local reading summary. No book titles, account details or network requests. */
public final class ReadingWidget extends AppWidgetProvider {
    private static final String PREFS = "reading_widget";

    static void publish(Context context, String day, String time, String streak, String prompt) {
        SharedPreferences prefs = context.getSharedPreferences(PREFS, 0);
        if (day.equals(prefs.getString("day", "")) && time.equals(prefs.getString("time", ""))
                && streak.equals(prefs.getString("streak", ""))) return;
        prefs.edit().putString("day", day).putString("time", time).putString("streak", streak)
                .putString("prompt", prompt).apply();
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        if (manager != null) {
            int[] ids = manager.getAppWidgetIds(new ComponentName(context, ReadingWidget.class));
            if (ids.length > 0) new ReadingWidget().onUpdate(context, manager, ids);
        }
    }

    // APK resources are linked after the Java helper has been compiled.
    private static int resource(Context context, String type, String name) {
        return context.getResources().getIdentifier(name, type, context.getPackageName());
    }

    @Override public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        SharedPreferences prefs = context.getSharedPreferences(PREFS, 0);
        boolean current = LocalDate.now().toString().equals(prefs.getString("day", ""));
        String pkg = context.getPackageName();
        RemoteViews views = new RemoteViews(pkg, resource(context, "layout", "reading_week"));
        String prompt = prefs.getString("prompt", context.getResources().getConfiguration()
                .getLocales().get(0).getLanguage().equals("es") ? "Abrir biblioteca" : "Open library");
        views.setTextViewText(resource(context, "id", "week_time"), current ? prefs.getString("time", "") : prompt);
        views.setTextViewText(resource(context, "id", "week_streak"), current ? prefs.getString("streak", "") : "");
        Intent open = context.getPackageManager().getLaunchIntentForPackage(pkg);
        if (open != null) {
            views.setOnClickPendingIntent(resource(context, "id", "week_card"),
                    PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        }
        manager.updateAppWidget(ids, views);
    }
}
