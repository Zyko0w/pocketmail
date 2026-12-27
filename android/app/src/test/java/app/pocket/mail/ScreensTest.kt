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
