namespace Opal.Services;

/// <summary>
/// High-refresh sub-stepped spring integrator (60–240+ Hz) producing authentic
/// Apple Dynamic Island snappy morphing (~220–260 ms) with deterministic settle.
/// </summary>
public struct SpringValue
{
    public double Value;
    public double Velocity;
    public double Target;

    public SpringValue(double initial)
    {
        Value = initial;
        Target = initial;
        Velocity = 0;
    }

    public bool IsSettled => Math.Abs(Target - Value) < 0.05 && Math.Abs(Velocity) < 0.25;

    public void Snap(double v)
    {
        Value = v;
        Target = v;
        Velocity = 0;
    }

    public double Step(double dt, double stiffness = 560.0, double damping = 36.0)
    {
        if (IsSettled)
        {
            Value = Target;
            Velocity = 0;
            return Value;
        }

        double remaining = Math.Clamp(dt, 0.0005, 0.033);
        const double maxSubStep = 1.0 / 240.0;
        while (remaining > 0.0)
        {
            double stepDt = remaining > maxSubStep ? maxSubStep : remaining;
            double force = (Target - Value) * stiffness;
            double accel = force - Velocity * damping;
            Velocity += accel * stepDt;
            Value += Velocity * stepDt;
            remaining -= stepDt;
        }

        if (IsSettled)
        {
            Value = Target;
            Velocity = 0;
        }
        return Value;
    }
}
