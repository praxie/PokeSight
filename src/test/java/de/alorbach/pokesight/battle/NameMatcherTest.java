package de.alorbach.pokesight.battle;

import de.alorbach.pokesight.ruleset.Language;
import de.alorbach.pokesight.ruleset.Ruleset;
import de.alorbach.pokesight.ruleset.RulesetLoader;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;
import org.junit.jupiter.params.provider.ValueSource;

import java.util.Map;
import java.util.Set;

import static org.assertj.core.api.Assertions.assertThat;

class NameMatcherTest {

    private static final Ruleset GEN4 = RulesetLoader.load("gen4");
    private final NameMatcher english = new NameMatcher(GEN4, Language.EN);
    private final NameMatcher german = new NameMatcher(GEN4, Language.DE);

    @Test
    void nearNamesAreSpelledAsInTheGame() {
        assertThat(english.nearName("GENGAR", 0)).contains("Gengar");
        assertThat(english.nearName("NIDORAN♀", 0)).contains("Nidoran♀");
        assertThat(english.nearName("GENGAQ", 1)).isEmpty(); // R/Q are no look-alikes
        assertThat(english.nearName("GEMGAR", 1)).contains("Gengar"); // N/M look alike
        assertThat(english.nearName("GENGA", 2)).isEmpty(); // a letter fewer
        assertThat(german.nearName("Ramoth", 0)).isEmpty(); // not in Gen 4
    }

    @Test
    void theTeamIsFoundDespiteMoreMisreadLetters() {
        Set<Integer> team = Set.of(160, 94); // Feraligatr, Gengar

        assertThat(english.match("PERAIIGAIK")).isEmpty(); // 3 letters off: too far among all species
        assertThat(english.match("PERAIIGAIK", team)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(160));
        assertThat(english.match("WATER", team)).isEmpty(); // a type label beside the box is no team member
    }

    @Test
    void aNicknameInTheOwnBoxIsThatTeamMember() {
        NameMatcher.Preferred team = new NameMatcher.Preferred(Set.of(160, 94), Map.of("Gator", PokemonId.of(160)));

        assertThat(english.match("GATOR")).isEmpty(); // no species
        assertThat(english.match("GATOR", team)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(160));
        assertThat(english.match("CATOR", team)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(160)); // look-alike
        assertThat(english.match("GENGAR", team)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(94));
    }

    @Test
    void aNicknameLikeItsOwnSpeciesNameDoesNotMakeItAmbiguous() {
        NameMatcher.Preferred team = new NameMatcher.Preferred(Set.of(160), Map.of("Feraligat", PokemonId.of(160)));

        assertThat(english.match("PERAIIGAIK", team)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(160));
    }

    @Test
    void anotherSpeciesNeedsAStrictMatchAndWinsOnlyIfCloser() {
        assertThat(english.match("GENGAR", Set.of(160))).map(NameMatcher.Match::pokemon).contains(PokemonId.of(94)); // an ally's
        assertThat(english.match("NIDORXXX", Set.of(30, 33))).isEmpty(); // Nidorina or Nidorino: ambiguous
    }

    @ParameterizedTest
    @CsvSource({
            "GENGAR, 94",
            "gengar, 94",
            "GENGAP, 94",       // one misread letter
            "G3NGAR, 94",       // unmapped digit: dropped, leaving a distance of 1
            "MR. MIME, 122",
            "FARFETCH'D, 83",
            "BIBAREL, 400",
            "B1BAREL, 400",     // 1 read for I
            "TENTACRUEL, 73",
    })
    void matchesEnglishNames(String text, int speciesId) {
        assertThat(english.match(text)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(speciesId));
    }

    @ParameterizedTest
    @CsvSource({
            "GARADOS, 130",
            "BURMADAME, 413",
            "GLURAK, 6",
            "PANTIMOS, 122",
    })
    void matchesGermanNames(String text, int speciesId) {
        assertThat(german.match(text)).map(NameMatcher.Match::pokemon).contains(PokemonId.of(speciesId));
    }

    @Test
    void ignoresAccentsAndUmlautDots() {
        // OCR often loses the dots of umlauts in pixel fonts.
        assertThat(NameMatcher.normalize("Flegmon Ä ö ü")).isEqualTo("FLEGMONAOU");
        assertThat(NameMatcher.normalize("Nidoran♀")).isEqualTo("NIDORAN");
    }

    @ParameterizedTest
    @ValueSource(strings = {"", "AB", "Lv", "WHAT WILL", "FIGHT", "BAG", "XYZXYZXYZ"})
    void rejectsTextThatIsNoName(String text) {
        assertThat(english.match(text)).isEmpty();
    }

    @Test
    void shortNamesMustMatchExactly() {
        assertThat(english.match("MEW")).map(NameMatcher.Match::pokemon).contains(PokemonId.of(151));
        assertThat(english.match("MEX")).isEmpty();
    }

    @Test
    void fourLetterNamesOnlyAllowLookAlikes() {
        assertThat(english.match("AREA")).isEmpty(); // 1 full letter off ABRA
        assertThat(english.match("SELL")).isEmpty(); // 1 full letter off SEEL
        assertThat(english.match("OBRA")).isEmpty(); // 1 full letter off ABRA
        assertThat(english.match("ABRA")).map(NameMatcher.Match::pokemon).contains(PokemonId.of(63));
        assertThat(english.match("SEEL")).map(NameMatcher.Match::pokemon).contains(PokemonId.of(86));
        assertThat(english.match("ONLX")).map(NameMatcher.Match::pokemon).contains(PokemonId.of(95)); // L/I look-alike
    }

    @Test
    void computesEditDistance() {
        assertThat(NameMatcher.ocrDistance("GENGAR", "GENGAR")).isZero();
        assertThat(NameMatcher.ocrDistance("GENGAP", "GENGAR")).isEqualTo(2);
        assertThat(NameMatcher.ocrDistance("GENAR", "GENGAR")).isEqualTo(2);
        assertThat(NameMatcher.ocrDistance("", "ABC")).isEqualTo(6);
        assertThat(NameMatcher.ocrDistance("SCHISSY", "SCHIGGY")).isEqualTo(2); // G/S look alike: half a letter each
    }

    @Test
    void matchesTheRegionalFormInGamesOfThatRegion() {
        Ruleset gen7 = RulesetLoader.load("gen7");
        assertThat(new NameMatcher(gen7, Language.EN, "alola").match("Meowth"))
                .map(NameMatcher.Match::pokemon).contains(new PokemonId(52, 1));    // Alolan Meowth
        assertThat(new NameMatcher(gen7, Language.EN, null).match("Meowth"))
                .map(NameMatcher.Match::pokemon).contains(PokemonId.of(52));
        assertThat(new NameMatcher(gen7, Language.DE, "alola").match("Bisasam"))
                .map(NameMatcher.Match::pokemon).contains(PokemonId.of(1));         // no regional form
    }
}
