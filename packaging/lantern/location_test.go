package main

import "testing"

var testServers = []serverInfo{
	{Tag: "de-fra-2", CountryCode: "DE", Country: "Germany", City: "Frankfurt"},
	{Tag: "de-fra-1", CountryCode: "DE", Country: "Germany", City: "Frankfurt"},
	{Tag: "de-ber-1", CountryCode: "DE", Country: "Germany", City: "Berlin"},
	{Tag: "nl-ams-1", Country: "NL", City: "Amsterdam"},
	{Tag: "us-nyc-1", CountryCode: "US", Country: "United States", City: "New York"},
	{Tag: "mystery", Country: "Atlantis", City: "Nowhere"},
	{Tag: "", CountryCode: "FR", City: "Paris"},
}

func TestNormalizeCountry(t *testing.T) {
	for raw, want := range map[string]string{"": "", " de ": "DE", "NL": "NL"} {
		got, ok := normalizeCountry(raw)
		if !ok || got != want {
			t.Errorf("normalizeCountry(%q) = %q, %v; want %q, true", raw, got, ok, want)
		}
	}
	for _, raw := range []string{"DEU", "D1", "d", "!!"} {
		if _, ok := normalizeCountry(raw); ok {
			t.Errorf("normalizeCountry(%q) accepted, want rejection", raw)
		}
	}
}

func TestPickTagFromCountry(t *testing.T) {
	if got := pickTag(testServers, "DE"); got != "de-ber-1" {
		t.Errorf("pickTag DE = %q, want de-ber-1 (city, then tag)", got)
	}
	// Country carried only as a two-letter Country still matches.
	if got := pickTag(testServers, "NL"); got != "nl-ams-1" {
		t.Errorf("pickTag NL = %q, want nl-ams-1", got)
	}
}

func TestPickTagFallsBackToSmart(t *testing.T) {
	// No choice, a country Lantern no longer offers, and an empty
	// list all mean Smart Location (empty tag), never a dead tag.
	for _, country := range []string{"", "JP", "FR"} {
		if got := pickTag(testServers, country); got != "" {
			t.Errorf("pickTag(%q) = %q, want Smart fallback", country, got)
		}
	}
	if got := pickTag(nil, "DE"); got != "" {
		t.Errorf("pickTag(nil, DE) = %q, want Smart fallback", got)
	}
}

func TestLocationEntries(t *testing.T) {
	entries := locationEntries(testServers)
	want := []string{"DE", "NL", "US"}
	if len(entries) != len(want) {
		t.Fatalf("entries = %+v, want codes %v", entries, want)
	}
	for i, code := range want {
		if entries[i].CountryCode != code {
			t.Errorf("entries[%d] = %q, want %q", i, entries[i].CountryCode, code)
		}
	}
	de := entries[0]
	if de.Country != "Germany" || len(de.Cities) != 2 ||
		de.Cities[0] != "Berlin" || de.Cities[1] != "Frankfurt" {
		t.Errorf("DE entry = %+v, want Germany with Berlin and Frankfurt", de)
	}
}
