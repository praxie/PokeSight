package de.alorbach.pokesight.ui;

import org.junit.jupiter.api.Test;

import static org.assertj.core.api.Assertions.assertThat;

class PokemonCardTest {

    @Test
    void classifiesBaseStatTiers() {
        assertThat(PokemonCard.statTier(49)).isEqualTo("stat-low");
        assertThat(PokemonCard.statTier(50)).isEqualTo("stat-below");
        assertThat(PokemonCard.statTier(74)).isEqualTo("stat-below");
        assertThat(PokemonCard.statTier(75)).isEqualTo("stat-avg");
        assertThat(PokemonCard.statTier(99)).isEqualTo("stat-avg");
        assertThat(PokemonCard.statTier(100)).isEqualTo("stat-high");
        assertThat(PokemonCard.statTier(124)).isEqualTo("stat-high");
        assertThat(PokemonCard.statTier(125)).isEqualTo("stat-very-high");
    }
}
