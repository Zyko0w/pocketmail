package app.pocket.mail

import android.graphics.Bitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeRight
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule as TestRule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config as Robo
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Robo(sdk = [36], qualifiers = "fr-w400dp-h860dp-xxhdpi", application = android.app.Application::class)
class ScreensTest {
    @get:TestRule val ui = createComposeRule()
    private lateinit var s: State

    private fun start(fake: Fake = Fake()): Fake {
        s = State(Api(fake), CoroutineScope(SupervisorJob() + Dispatchers.Main))
        s.reload()
        ui.setContent { PocketTheme(s.config.settings.theme) { Root(s) } }
        until { s.ready && !s.loading }
        return fake
    }

    private fun until(what: () -> Boolean) = ui.waitUntil(5000) { org.robolectric.shadows.ShadowLooper.idleMainLooper(); what() }
    private fun shot(name: String) {
        ui.waitForIdle()
        val f = File("build/shots/$name.png").apply { parentFile!!.mkdirs() }
        f.outputStream().use { ui.onRoot().captureToImage().asAndroidBitmap().compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
    private fun text(t: String) = ui.onNodeWithText(t)
    private fun icon(t: String) = ui.onNodeWithContentDescription(t)

    @Test fun accueil() {
        start(Fake(Config()))
        text("Ajouter un compte").assertExists()
        shot("accueil")
    }

    @Test fun listeEtDossiers() {
        start()
        text("Maman").assertExists()
        // Deux messages d'une même conversation : une seule ligne, dépliable.
        ui.onAllNodesWithText("Hugo Petit").assertCountIs(0)
        shot("liste")
        icon("Dossiers").performClick()
        ui.waitForIdle()
        shot("dossiers")
    }

    /** Les actions courantes restent dans le tiers bas de l'écran, avec des cibles d'au moins 48 dp. */
    @Test fun actionsSousLePouce() {
        start()
        fun check(vararg names: String) = with(ui.density) {
            val height = ui.onRoot().fetchSemanticsNode().size.height
            for (n in names) {
                val b = icon(n).fetchSemanticsNode().boundsInRoot
                assertTrue("$n trop haut", b.top > height * .66f)
                assertTrue("$n trop petit", b.height.toDp().value >= 48f && b.width.toDp().value >= 48f)
            }
        }
        check("Dossiers", "Rechercher", "Non lus", "Nouveau message")
        text("Inès Caron").performClick()
        ui.waitForIdle()
        check("Répondre", "À tous", "Archiver", "Supprimer", "Plus d’actions")
        s.back()
        ui.waitForIdle()
        text("Maman").performTouchInput { longClick() }
        ui.waitForIdle()
        check("Archiver", "Supprimer", "Marquer lus", "Déplacer", "Plus d’actions")
    }

    @Test fun envoiProgramme() {
        val f = start()
        s.write(listOf(Person(email = "zoe@x.fr")), "Rendez-vous")
        ui.waitForIdle()
        icon("Programmer l’envoi").performClick()
        text("Demain matin").performClick()
        until { f.last("schedule") != null && s.stack.size == 1 }
        assertTrue(f.last("schedule")!!.let { it.contains("zoe@x.fr") && it.contains("\"at\":") })
        assertNull(f.last("send"))
    }

    @Test fun menageParExpediteur() {
        val f = start()
        s.open(Screen.Cleanup)
        until { ui.onAllNodesWithText("Lettre Design").fetchSemanticsNodes().isNotEmpty() }
        shot("menage")
        text("Se désabonner").performClick()
        until { f.last("unsubscribe") != null }
        ui.onAllNodesWithText("Supprimer")[0].performClick()
        text("Supprimer 312 messages ?").assertExists()
        ui.onAllNodesWithText("Supprimer").let { it[it.fetchSemanticsNodes().size - 1].performClick() }
        until { f.last("move_to_role") != null }
        assertTrue(f.last("move_to_role")!!.contains("\"trash\""))
        until { s.notice?.action == "Annuler" }
    }

    @Test fun conversationEtSignature() {
        start()
        text("Inès Caron").performClick()
        until { ui.onAllNodesWithText("CONVERSATION · 2 MESSAGES").fetchSemanticsNodes().isNotEmpty() }
        ui.onAllNodesWithText("Signature valable", substring = true).assertCountIs(1)
        text("Maquettes : notre réponse").performScrollTo()
        shot("conversation")
        text("Maquettes : notre réponse").performClick()
        ui.waitForIdle()
        assertEquals("Maquettes : notre réponse", (s.stack.last() as Screen.Read).row.subject)
    }

    /** Sans clé du destinataire, rien ne part ; avec, le message part chiffré. */
    @Test fun messageChiffre() {
        val f = start()
        s.write(listOf(Person(email = "inconnu@x.fr")), "Secret")
        ui.waitForIdle()
        icon("Protéger").performClick()
        text("Chiffrer et signer").performClick()
        ui.onAllNodesWithText("Pas de clé pour inconnu@x.fr.").assertCountIs(1)
        shot("chiffrer")
        icon("Envoyer").performClick()
        until { s.notice?.bad == true }
        assertEquals(Screen.Write::class, s.stack.last()::class)
        assertNull(f.last("send"))
        s.back()
        s.write(listOf(Person(email = "lea@client.fr")), "Secret")
        ui.waitForIdle()
        icon("Protéger").performClick()
        text("Chiffrer et signer").performClick()
        icon("Envoyer").performClick()
        until { s.stack.size == 1 }
        ui.runOnIdle { s.flush() }
        until { f.last("send") != null }
        assertTrue(f.last("send")!!.contains("\"protect\":\"encrypt\""))
    }

    @Test fun clesDeChiffrement() {
        val f = start()
        s.open(Screen.Keys)
        until { ui.onAllNodesWithText("lea@client.fr").fetchSemanticsNodes().isNotEmpty() }
        shot("cles")
        ui.onAllNodesWithText("Créer une clé")[0].performScrollTo().performClick()
        until { f.last("create_key") != null }
    }

    @Test fun filtreNonLus() {
        val f = start()
        icon("Non lus").performClick()
        until { f.last("list")!!.contains("\"unread\":true") && !s.loading }
        text("Banque").assertDoesNotExist()
    }

    @Test fun rechercheAuClavier() {
        val f = start()
        icon("Rechercher").performClick()
        ui.waitForIdle()
        shot("recherche")
        icon("Rechercher").performTextInput("de:zoe devis")
        icon("Rechercher").performImeAction()
        until { f.last("list")!!.contains("\"from\":\"zoe\"") }
        assertTrue(f.last("list")!!.contains("\"text\":\"devis\""))
    }

    @Test fun glisserArchiveOuSupprime() {
        val f = start()
        text("Maman").performTouchInput { swipeRight(startX = 0f, endX = 1000f) }
        until { f.last("move_to_role") != null }
        assertTrue(f.last("move_to_role")!!.let { it.contains("\"archive\"") && it.contains("\"uid\":96") })
        text("Maman").assertDoesNotExist()
        text("Banque").performTouchInput { swipeLeft(startX = 1000f, endX = 0f) }
        until { f.last("move_to_role")!!.contains("\"trash\"") }
        assertTrue(f.last("move_to_role")!!.contains("\"uid\":95"))
    }

    @Test fun annulerUnArchivage() {
        val f = start()
        text("Maman").performTouchInput { swipeRight(startX = 0f, endX = 1000f) }
        until { s.notice?.action == "Annuler" }
        text("Annuler").performClick()
        until { f.last("undo_move") != null }
        assertTrue(f.last("undo_move")!!.contains("\"to\":\"Archive\""))
    }

    @Test fun meLeRappeler() {
        val f = start()
        text("Inès Caron").performClick()
        icon("Plus d’actions").performClick()
        text("Me le rappeler plus tard…").performClick()
        text("Demain matin").performClick()
        until { f.last("snooze") != null }
        assertTrue(f.last("snooze")!!.contains("\"uid\":100"))
        assertEquals(1, s.stack.size)
    }

    /** Un réglage changé ici ne doit pas effacer ceux du PC. */
    @Test fun reglagesDuPcConserves() {
        val f = start()
        s.settings { it.copy(theme = "light") }
        until { f.last("set_settings") != null }
        assertTrue(f.last("set_settings")!!.let { it.contains("Travail") && it.contains("Modèle") })
    }

    @Test fun selectionMultiple() {
        val f = start()
        text("Maman").performTouchInput { longClick() }
        text("Banque").performClick()
        assertEquals(2, s.picked.size)
        shot("selection")
        icon("Archiver").performClick()
        until { f.last("move_to_role") != null }
        assertTrue(f.last("move_to_role")!!.let { it.contains("96") && it.contains("95") })
        assertTrue(s.picked.isEmpty())
    }

    @Test fun toutSelectionner() {
        val f = start(Fake().apply { paged = true })
        text("Maman").performTouchInput { longClick() }
        icon("Tout sélectionner").performClick()
        until { s.picked.size == Fake.rows.size }
        shot("tout-selectionner")
        icon("Marquer lus").performClick()
        until { f.last("mark") != null }
        assertTrue(f.last("mark")!!.let { it.contains("\"uid\":100") && it.contains("\"uid\":77") })
        assertTrue(s.rows.all { it.seen })
    }

    @Test fun toutMarquerCommeLu() {
        val f = start()
        icon("Tout marquer comme lu").performClick()
        text("Marquer comme lus").performClick()
        until { f.last("read_all") != null && s.rows.all { it.seen } }
        assertTrue(f.last("read_all")!!.let { it.contains("\"a\"") && it.contains("\"b\"") && it.contains("INBOX") })
    }

    @Test fun optionsDeDossier() {
        val f = start()
        icon("Dossiers").performClick()
        ui.onAllNodesWithText("Voyages")[0].performScrollTo().performTouchInput { longClick() }
        text("Renommer").assertExists()
        text("Supprimer le dossier").assertExists()
        ui.onAllNodesWithText("Tout marquer comme lu")[0].performClick()
        until { s.ask != null }
        text("Marquer comme lus").performClick()
        until { f.last("read_all") != null }
        assertTrue(f.last("read_all")!!.contains("Voyages"))
    }

    @Test fun invitation() {
        start()
        text("SNCF Connect").performClick()
        until { ui.onAllNodesWithText("Point maquettes", substring = true).fetchSemanticsNodes().isNotEmpty() }
        text("Ajouter à mon agenda").assertExists()
        shot("invitation")
        val i = eventIntent(Fake.invited.invite!!)
        assertEquals(1_798_448_400_000, i.getLongExtra(android.provider.CalendarContract.EXTRA_EVENT_BEGIN_TIME, 0))
        assertEquals("Salle 2", i.getStringExtra(android.provider.CalendarContract.Events.EVENT_LOCATION))
    }

    @Test fun signatureAvecLogo() {
        val pixel = "<img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==\" alt=\"\" width=\"1\">"
        val signed = Fake.sample.accounts[0].signed("Camille", pixel)
        assertEquals("<p>Camille</p><p>$pixel</p>", signed.signatureHtml)
        assertEquals("", signed.signed("Camille", "").signatureHtml)
        val f = start(Fake(Fake.sample.copy(accounts = listOf(signed), settings = Fake.sample.settings.copy(undoSendSecs = 0))))
        s.write(listOf(Person("", "a@b.fr")), "Test")
        text("Votre signature sera ajoutée").assertExists()
        shot("signature")
        s.send(s.stack.last() as Screen.Write)
        until { f.last("send") != null }
        assertTrue(f.last("send")!!.contains("Camille</p><p><img src="))
        s.write(listOf(Person("", "a@b.fr")), "Test")
        icon("Ne pas signer ce message").performClick()
        ui.onAllNodesWithText("Votre signature sera ajoutée").assertCountIs(0)
    }

    @Test fun boiteRepliee() {
        start()
        icon("Dossiers").performClick()
        ui.onAllNodesWithText("Voyages").assertCountIs(2)
        text(s.config.accounts[1].title).performScrollTo().performClick()
        ui.onAllNodesWithText("Voyages").assertCountIs(1)
    }

    /** Un second Gmail garde son propre identifiant, sans toucher à celui des réglages. */
    @Test fun secondGmail() {
        val f = start(Fake().apply { googleReady = true })
        s.open(Screen.AddAccount())
        ui.onAllNodes(hasSetTextAction())[0].performTextInput("autre@gmail.com")
        text("Continuer").performClick()
        until { f.last("discover") != null && !ui.onAllNodesWithText("Autre identifiant Google").fetchSemanticsNodes().isEmpty() }
        text("Autre identifiant Google").performScrollTo().performClick()
        val fields = ui.onAllNodes(hasSetTextAction())
        fields[2].performScrollTo().performTextInput("id-2")
        fields[3].performScrollTo().performTextInput("secret-2")
        text("Se connecter avec Google").performScrollTo().performClick()
        until { f.last("add_oauth_account") != null }
        assertTrue(f.last("add_oauth_account")!!.contains("\"clientId\":\"id-2\""))
        assertTrue(f.last("set_google_secret")!!.contains("\"client\":\"id-2\""))
        assertNull(f.last("set_settings"))
    }

    @Test fun widget() {
        val context = org.robolectric.RuntimeEnvironment.getApplication()
        val rows = Rows(context, Api(Fake())).apply { onDataSetChanged() }
        assertEquals(5, rows.count)
        // Mise en page réelle, telle que le lanceur l'affichera : cadre et lignes.
        val frame = android.view.LayoutInflater.from(context).inflate(R.layout.widget, null) as android.view.ViewGroup
        frame.findViewById<android.view.View>(R.id.empty).visibility = android.view.View.GONE
        frame.findViewById<android.widget.ListView>(R.id.list).adapter = object : android.widget.BaseAdapter() {
            override fun getCount() = rows.count
            override fun getItem(i: Int) = i
            override fun getItemId(i: Int) = i.toLong()
            override fun getView(i: Int, old: android.view.View?, parent: android.view.ViewGroup) = rows.getViewAt(i)!!.apply(context, parent)
        }
        val (w, h) = 1000 to 760
        frame.measure(android.view.View.MeasureSpec.makeMeasureSpec(w, android.view.View.MeasureSpec.EXACTLY), android.view.View.MeasureSpec.makeMeasureSpec(h, android.view.View.MeasureSpec.EXACTLY))
        frame.layout(0, 0, w, h)
        val b = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        frame.draw(android.graphics.Canvas(b))
        File("build/shots/widget.png").apply { parentFile!!.mkdirs() }.outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
        val first = rows.getViewAt(0)!!.apply(context, frame)
        assertEquals("Inès Caron", first.findViewById<android.widget.TextView>(R.id.who).text.toString())
        assertNull(rows.getViewAt(99))
    }

    /** Une autre application ne peut pas faire afficher un faux message. */
    @Test fun messageForge() {
        val context = org.robolectric.RuntimeEnvironment.getApplication()
        val row = Fake.rows[0]
        val ours = android.content.Intent().putExtras(App.ticket(context, row))
        val forged = android.content.Intent().putExtra("message", ours.getStringExtra("message"))
        assertNull(App.redeem(context, forged))
        assertNull(App.redeem(context, forged.putExtra("message", ours.getStringExtra("message")).putExtra("seal", "deviné")))
        assertEquals(row, App.redeem(context, ours))
        assertNull(App.redeem(context, ours))
    }

    @Test fun surveillanceSelonLesReglages() {
        val context = org.robolectric.RuntimeEnvironment.getApplication()
        val shadow = org.robolectric.Shadows.shadowOf(context)
        Listen.follow(context, Fake.sample)
        assertNull(shadow.nextStartedService)
        Listen.follow(context, Fake.sample.copy(settings = Fake.sample.settings.copy(instant = true)))
        assertEquals(Listen::class.java.name, shadow.nextStartedService.component!!.className)
        Listen.follow(context, Fake.sample.copy(settings = Fake.sample.settings.copy(instant = true, notifications = false)))
        assertNull(shadow.nextStartedService)
    }

    @Test fun ordreDesBoites() {
        val f = start()
        val (first, second) = s.config.accounts
        icon("Dossiers").performClick()
        icon("Changer l’ordre des boîtes").performScrollTo().performClick()
        icon("Monter ${first.title}").assertIsNotEnabled()
        icon("Descendre ${first.title}").performClick()
        until { f.last("order_accounts") != null }
        assertEquals(listOf(second.id, first.id), s.config.accounts.map { it.id })
        shot("ordre")
    }

    // Sans écran : Robolectric se bloque dès qu'une boîte de dialogue contient un champ de texte.
    @Test fun renommerUnDossier() {
        val f = Fake()
        s = State(Api(f), CoroutineScope(SupervisorJob() + Dispatchers.Main))
        s.reload()
        until { s.ready && !s.loading }
        s.go(View.Path("a", "Voyages"))
        s.renameFolder(View.Path("a", "Voyages"), "Voyages")
        assertEquals("Voyages", s.ask!!.input)
        s.ask!!.run("Vacances")
        until { f.last("rename_folder") != null && s.view == View.Role("inbox") }
        assertTrue(f.last("rename_folder")!!.let { it.contains("Voyages") && it.contains("Vacances") })
    }

    @Test fun lectureEtReponse() {
        val f = start()
        text("Inès Caron").performClick()
        until { ui.onAllNodesWithText("maquettes-v3.pdf").fetchSemanticsNodes().isNotEmpty() }
        ui.mainClock.advanceTimeBy(1500)
        shot("lecture")
        until { f.last("mark") != null }
        assertTrue(f.last("mark")!!.contains("\"seen\""))
        icon("À tous").performClick()
        val d = (s.stack.last() as Screen.Write).draft
        assertEquals(listOf("ines@studio-nord.fr"), d.to.map { it.email })
        shot("reponse")
    }

    @Test fun messageSuspect() {
        val f = start()
        text("Banque").performClick()
        until { ui.onAllNodesWithText("Expéditeur non authentifié", substring = true).fetchSemanticsNodes().isNotEmpty() }
        shot("suspect")
        text("Afficher").performClick()
        until { f.last("message")!!.contains("\"images\":true") }
    }

    @Test fun envoiPuisAnnulation() {
        val f = start()
        icon("Nouveau message").performClick()
        icon("Envoyer").performClick()
        until { s.notice?.bad == true }
        icon("À").performTextInput("zoe@x.fr,")
        icon("Objet").performTextInput("Coucou")
        icon("Message").performTextInput("Voir la pièce jointe")
        shot("redaction")
        icon("Envoyer").performClick()
        text("Pièce jointe oubliée ?").assertExists()
        text("Envoyer quand même").performClick()
        until { s.notice?.action == "Annuler" }
        shot("annuler")
        text("Annuler").performClick()
        assertNull(f.last("send"))
        text("Coucou").assertExists()
        // Deuxième envoi : quitter l'application le déclenche tout de suite.
        icon("Envoyer").performClick()
        text("Envoyer quand même").performClick()
        ui.runOnIdle { s.flush() }
        until { f.last("send") != null }
        assertTrue(f.last("send")!!.contains("zoe@x.fr"))
    }

    @Test fun echecEnvoiGardeLeMessage() {
        val f = start()
        s.write(listOf(Person(email = "zoe@x.fr")), "Test")
        f.fail = Failure("network", "Serveur injoignable.")
        icon("Envoyer").performClick()
        ui.runOnIdle { s.flush() }
        until { s.notice?.action == "Rouvrir" }
        text("Rouvrir").performClick()
        assertTrue(s.stack.last() is Screen.Write)
    }

    @Test fun fermerGardeLeBrouillon() {
        val f = start()
        icon("Nouveau message").performClick()
        icon("Objet").performTextInput("À finir")
        icon("Fermer et garder le brouillon").performClick()
        until { s.stack.size == 1 }
        assertTrue(f.last("save_draft")!!.contains("À finir"))
    }

    @Test fun ajoutDeCompte() {
        val f = start(Fake(Config()))
        text("Ajouter un compte").performClick()
        ui.onNode(hasSetTextAction()).performTextInput("moi@gmail.com")
        text("Continuer").performClick()
        until { f.last("discover") != null && ui.onAllNodesWithText("Se connecter").fetchSemanticsNodes().isNotEmpty() }
        text("Se connecter").assertIsNotEnabled()
        ui.onAllNodes(hasSetTextAction())[2].performTextInput("abcd")
        text("Se connecter").assertIsEnabled()
        shot("compte")
        f.fail = Failure("auth", "Mot de passe refusé.")
        text("Se connecter").performScrollTo().performClick()
        until { ui.onAllNodesWithText("Mot de passe refusé.").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test fun connexionGoogleEnUnBouton() {
        val f = start(Fake(Config())).apply { googleReady = true }
        text("Ajouter un compte").performClick()
        ui.onNode(hasSetTextAction()).performTextInput("moi@gmail.com")
        text("Continuer").performClick()
        until { ui.onAllNodesWithText("Se connecter avec Google").fetchSemanticsNodes().isNotEmpty() }
        text("Identifiant client").assertDoesNotExist()
        shot("google")
        text("Se connecter avec Google").performClick()
        until { f.last("add_oauth_account") != null }
        assertTrue(f.last("add_oauth_account")!!.contains("\"auth\":\"google\""))
        assertNull(f.last("set_settings"))
    }

    @Test fun reglagesEtExport() {
        val f = start()
        s.open(Screen.Settings)
        ui.waitForIdle()
        shot("reglages")
        text("Exporter").performScrollTo().performClick()
        val fields = ui.onAllNodes(hasSetTextAction())
        fields[0].performTextInput("un mot de passe")
        fields[1].performTextInput("un autre")
        text("Me l’envoyer par mail").assertIsNotEnabled()
        ui.onAllNodes(hasSetTextAction())[1].performSemanticsReplace("un mot de passe")
        shot("export")
        text("Me l’envoyer par mail").performScrollTo().performClick()
        until { f.last("mail_export") != null }
        assertTrue(f.last("mail_export")!!.contains("\"account\":\"a\""))
        text("Clair").performScrollTo().performClick()
        until { f.last("set_settings").orEmpty().contains("\"light\"") }
        s.back()
        shot("liste-claire")
        assertFalse(s.config.settings.theme == "dark")
    }

    private fun androidx.compose.ui.test.SemanticsNodeInteraction.performSemanticsReplace(t: String) {
        fetchSemanticsNode().config[SemanticsActions.SetText].action!!.invoke(androidx.compose.ui.text.AnnotatedString(t))
        ui.waitForIdle()
    }
    private fun androidx.compose.ui.test.SemanticsNodeInteractionCollection.assertCountIs(n: Int) = assertEquals(n, fetchSemanticsNodes().size)
}
