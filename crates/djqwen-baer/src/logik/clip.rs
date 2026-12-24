//! Die Clips und die Rangfolge, wenn einer fehlt.

/// Bilder je Clip: 8 Schläge bei 30 Bildern/s. Alle Clips beginnen und enden gleich.
pub const BILDER: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Clip {
    Idle,
    Groove,
    Hype,
    Mix,
    Rede,
}

impl Clip {
    pub const ALLE: [Self; 5] = [Self::Idle, Self::Groove, Self::Hype, Self::Mix, Self::Rede];

    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Groove => "groove",
            Self::Hype => "hype",
            Self::Mix => "mix",
            Self::Rede => "rede",
        }
    }

    pub fn aus_name(name: &str) -> Option<Self> {
        Self::ALLE.into_iter().find(|c| c.name() == name)
    }

    /// Clip, der statt `self` gezeigt wird, wenn nur `vorhanden` da ist.
    pub fn ersatz(self, vorhanden: impl Fn(Self) -> bool) -> Option<Self> {
        let zuerst = match self {
            // Beim Reden steht er lieber ruhig, als zu tanzen.
            Self::Rede => [Self::Rede, Self::Idle, Self::Groove],
            c => [c, Self::Groove, Self::Idle],
        };
        zuerst.into_iter().chain(Self::ALLE).find(|&c| vorhanden(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ersatz_in_fester_rangfolge() {
        let nur = |da: &'static [Clip]| move |c| da.contains(&c);
        assert_eq!(Clip::Mix.ersatz(nur(&[Clip::Mix])), Some(Clip::Mix));
        assert_eq!(
            Clip::Mix.ersatz(nur(&[Clip::Idle, Clip::Groove])),
            Some(Clip::Groove)
        );
        assert_eq!(
            Clip::Rede.ersatz(nur(&[Clip::Idle, Clip::Groove])),
            Some(Clip::Idle)
        );
        assert_eq!(Clip::Rede.ersatz(nur(&[Clip::Hype])), Some(Clip::Hype));
        assert_eq!(Clip::Idle.ersatz(nur(&[])), None);
    }

    #[test]
    fn namen_sind_eindeutig_umkehrbar() {
        for c in Clip::ALLE {
            assert_eq!(Clip::aus_name(c.name()), Some(c));
        }
    }
}
