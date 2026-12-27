package app.pocket.mail

import android.content.Context
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.click
import androidx.compose.ui.unit.height
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Ce qui n'existe que sur un vrai Android : coffre matériel, vérification TLS et WebView. */
@RunWith(AndroidJUnit4::class)
class DeviceTest {
    @get:Rule val ui = createComposeRule()
    private val context: Context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun coffre() {
        val v = Vault(context)
        v.set("a", "sécrèt")
        v.set("b", "autre")
        assertEquals("sécrèt", Vault(context).get("a"))
        val prefs = context.getSharedPreferences("vault", Context.MODE_PRIVATE)
        assertFalse(prefs.all.values.any { it.toString().contains("autre") })
        // Un secret recopié sous un autre nom est refusé.
        prefs.edit().putString("a", prefs.getString("b", null)).commit()
        assertThrows(Exception::class.java) { v.get("a") }
        v.delete("a"); v.delete("b")
        assertNull(v.get("a"))
    }

    @Test fun certificatsVerifiesParAndroid() {
        val api = (context.applicationContext as App).api
        val p = runBlocking { api.ask<Provider>("discover") { arg("email", "test@posteo.de") } }
        assertTrue("$p", p.certain && p.imap.host.isNotEmpty())
    }

    @Test fun lienDansUnMail() {
        var got: Pair<String, String>? = null
        val html = "<a href='https://pirate.example/x' style='display:block;height:600px;background:#ddd'>www.banque.fr</a><script>document.body.innerHTML=''</script>"
        ui.setContent { PocketTheme("light") { Body(html, images = false, dark = false) { url, shown -> got = url to shown } } }
        ui.waitUntil(15_000) { ui.onRoot().getBoundsInRoot().height.value > 0 }
        ui.waitUntil(20_000) {
            ui.onRoot().performTouchInput { click(center.copy(y = 300f)) }
            Thread.sleep(700)
            got != null
        }
        assertEquals("https://pirate.example/x", got!!.first)
        assertEquals("banque.fr" to "pirate.example", deceptive(got!!.second, got!!.first))
    }

    /** Le type de service et ses permissions ne sont contrôlés que par un vrai Android. */
    @Suppress("DEPRECATION")
    @Test fun notificationsImmediates() {
        val app = context.applicationContext as App
        val config = Config(listOf(Account("x")), Settings())
        val manager = context.getSystemService(android.app.ActivityManager::class.java)
        fun running() = manager.getRunningServices(50).any { it.service.className == Listen::class.java.name && it.foreground }
        ui.setContent { PocketTheme("light") { Welcome(app.state) } }
        ui.waitForIdle()
        Listen.follow(context, config)
        ui.waitUntil(15_000) { app.listening && running() }
        // Notification masquée dans les réglages d'Android, comme le ferait l'utilisateur : le service continue.
        val robot = InstrumentationRegistry.getInstrumentation().uiAutomation
        fun find(n: android.view.accessibility.AccessibilityNodeInfo?): android.view.accessibility.AccessibilityNodeInfo? =
            if (n == null || n.isCheckable) n else (0 until n.childCount).firstNotNullOfOrNull { find(n.getChild(it)) }
        fun until(what: String, ok: () -> Boolean) {
            val end = System.currentTimeMillis() + 30_000
            while (!ok()) { assertTrue(what, System.currentTimeMillis() < end); Thread.sleep(500) }
        }
        if (android.os.Build.VERSION.SDK_INT >= 33) robot.grantRuntimePermission(context.packageName, android.Manifest.permission.POST_NOTIFICATIONS)
        assertFalse(Listen.hidden(context))
        context.startActivity(Listen.hiding(context))
        until("interrupteur introuvable") {
            var n = robot.rootInActiveWindow?.takeIf { it.packageName == "com.android.settings" }?.let(::find)
            while (n != null && !n.isClickable) n = n.parent
            n?.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK) == true
        }
        until("notification toujours active") { Listen.hidden(context) }
        Thread.sleep(3000)
        assertTrue("service arrêté", app.listening && running())
        robot.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        Listen.follow(context, config.copy(settings = Settings(saveBattery = true)))
        ui.waitUntil(15_000) { !app.listening && !running() }
    }
}
